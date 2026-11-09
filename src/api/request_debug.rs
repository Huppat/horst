//! TEMPORARY LLM request debugger.
//!
//! Removal path:
//! 1. Remove `pub mod request_debug;` from `src/api/mod.rs`.
//! 2. Remove the `RequestDebugLogger` field and calls from `src/api/client.rs`.
//! 3. Remove the workspace argument added to `LlmClient::new`.
//! 4. Delete this file.

use serde_json::Value;
use std::error::Error as StdError;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Temporary master switch. Set to `false` to disable all debug-file writes
/// without touching the request path.
const ENABLED: bool = true;

// Es wird NUR bei Fehlern geloggt (HTTP-/Transportfehler + vom Parser abgelehnte
// Modellantworten). Erfolgreiche/„korrekte" Anfragen werden bewusst NICHT geschrieben.
const LAST_ERROR_REQUEST: &str = "horst_llm_request_last_error.json";
const LAST_ERROR: &str = "horst_llm_error_last.txt";
const LAST_INVALID_RESPONSE: &str = "horst_llm_response_last_invalid.txt";

/// Text-Dumps (Antwort-/Fehlertexte) auf die letzten N Zeichen kürzen.
const MAX_DUMP_CHARS: usize = 2000;

// Rollierendes Protokoll ALLER Runden (Erfolg + Fehler) — im Unterschied zu den
// LAST_*-Dateien oben (nur Fehler, wird überschrieben) hier jede Runde als eigene
// Zeile, damit man den zeitlichen Ablauf nachvollziehen kann. Roh, keine gekürzten
// Felder — damit auch Provider-Dialekt-Eigenheiten im echten Request sichtbar bleiben.
// EINE Ausnahme: Denktext (siehe `strip_reasoning_text`), der soll laut Absicht nirgends
// auf der Festplatte landen.
// Älteste Zeilen fallen raus, sobald die Datei über MAX_RECENT_LOG_BYTES wächst.
// 300 KB statt 150 KB: die Runden mit `setze_plan` sind die ersten eines Tasks — bei 150 KB
// waren genau die weg, bevor man nachsehen wollte, ob der Plan wirklich fortgeschrieben wurde.
const RECENT_LOG: &str = "horst_llm_recent.jsonl";
const MAX_RECENT_LOG_BYTES: usize = 300_000;

/// Felder, in denen der Request DENKTEXT mit sich führt (seit dem Zwei-Runden-Echo in
/// `ModelHistory::keep_recent_reasoning`). Werden aus jeder Debug-Datei entfernt.
/// Die Request-EINSTELLUNGEN (`reasoning`, `reasoning_effort`, `chat_template_kwargs`)
/// bleiben dagegen erhalten — die sind gerade für Dialekt-Probleme interessant.
const REASONING_TEXT_FIELDS: [&str; 2] = ["reasoning_content", "reasoning_details"];

#[derive(Debug, Clone)]
pub struct RequestDebugLogger {
    workspace: PathBuf,
}

impl RequestDebugLogger {
    pub fn new(workspace: impl AsRef<Path>) -> Self {
        Self {
            workspace: workspace.as_ref().to_path_buf(),
        }
    }

    /// Eine vom Parser abgelehnte (aber HTTP-200) Modellantwort festhalten. Eigene Datei,
    /// damit sie NICHT von der nächsten erfolgreichen Antwort überschrieben wird.
    pub fn write_invalid_response(&self, response_debug: &str) {
        if !ENABLED {
            return;
        }
        let text = format!(
            "timestamp_unix_ms={}\nreason=parser rejected model response (e.g. tool call missing required field)\n\n{}",
            unix_timestamp_ms(),
            tail_chars(response_debug, MAX_DUMP_CHARS)
        );
        self.write_text(LAST_INVALID_RESPONSE, &text);
        self.print_error_location();
    }

    pub fn write_transport_error(
        &self,
        api_url: &str,
        request: &Value,
        elapsed: Duration,
        error: &reqwest::Error,
    ) {
        if !ENABLED {
            return;
        }

        self.write_error_request(api_url, request, elapsed, None);

        let details = format!(
            concat!(
                "timestamp_unix_ms={}\n",
                "api_url={}\n",
                "phase=send\n",
                "elapsed_ms={}\n",
                "is_timeout={}\n",
                "is_connect={}\n",
                "is_request={}\n",
                "is_body={}\n",
                "is_decode={}\n",
                "status={:?}\n",
                "display={}\n",
                "debug={:?}\n",
                "error_chain:\n{}"
            ),
            unix_timestamp_ms(),
            api_url,
            elapsed.as_millis(),
            error.is_timeout(),
            error.is_connect(),
            error.is_request(),
            error.is_body(),
            error.is_decode(),
            error.status(),
            error,
            error,
            format_error_chain(error)
        );
        self.write_text(LAST_ERROR, &details);
        self.print_error_location();
    }

    pub fn write_response_error(
        &self,
        api_url: &str,
        request: &Value,
        elapsed: Duration,
        phase: &str,
        status: Option<u16>,
        details: &str,
        response_body: Option<&str>,
    ) {
        if !ENABLED {
            return;
        }

        self.write_error_request(api_url, request, elapsed, status);

        let text = format!(
            concat!(
                "timestamp_unix_ms={}\n",
                "api_url={}\n",
                "phase={}\n",
                "elapsed_ms={}\n",
                "http_status={:?}\n",
                "details={}\n",
                "\nresponse_body:\n{}"
            ),
            unix_timestamp_ms(),
            api_url,
            phase,
            elapsed.as_millis(),
            status,
            details,
            tail_chars(response_body.unwrap_or("(not available)"), MAX_DUMP_CHARS)
        );
        self.write_text(LAST_ERROR, &text);
        self.print_error_location();
    }

    /// Jede Runde (Erfolg oder Fehler) als eine JSON-Zeile an das rollierende
    /// Protokoll anhängen. `response` ist bereits das fertige Ergebnis-Objekt
    /// (Modellantwort ODER Fehlerbeschreibung) — roh, ohne Kürzung.
    pub fn log_round(&self, request: &Value, response: &Value) {
        if !ENABLED {
            return;
        }
        let line = serde_json::json!({
            "timestamp_unix_ms": unix_timestamp_ms(),
            "request": strip_reasoning_text(request),
            "response": response,
        });
        let Ok(serialized) = serde_json::to_string(&line) else {
            eprintln!("[Horst DEBUG] recent-log line could not be serialized");
            return;
        };
        if let Err(error) = self.append_and_trim_recent_log(&serialized) {
            eprintln!(
                "[Horst DEBUG] could not update {}: {}",
                self.debug_path(RECENT_LOG).display(),
                error
            );
        }
    }

    /// Liegt unter `sessions/`, damit es in `skip_dirs` (`src/fs/scan.rs`) fällt.
    fn debug_dir(&self) -> PathBuf {
        let dir = self.workspace.join("sessions");
        let _ = fs::create_dir_all(&dir);
        dir
    }

    fn debug_path(&self, filename: &str) -> PathBuf {
        self.debug_dir().join(filename)
    }

    fn append_and_trim_recent_log(&self, new_line: &str) -> std::io::Result<()> {
        let path = self.debug_path(RECENT_LOG);
        let existing = fs::read_to_string(&path).unwrap_or_default();

        let mut lines: Vec<&str> = existing.lines().collect();
        lines.push(new_line);

        // Älteste Zeilen verwerfen, bis die Gesamtgröße wieder unter den Deckel passt.
        let mut total: usize = lines.iter().map(|l| l.len() + 1).sum();
        let mut start = 0;
        while total > MAX_RECENT_LOG_BYTES && start < lines.len() - 1 {
            total -= lines[start].len() + 1;
            start += 1;
        }

        let mut content = lines[start..].join("\n");
        content.push('\n');
        atomic_write(&path, content.as_bytes())
    }

    fn print_error_location(&self) {
        eprintln!(
            "[Horst DEBUG] LLM request debug written to {}",
            self.debug_dir().display()
        );
    }

    fn write_error_request(
        &self,
        api_url: &str,
        request: &Value,
        elapsed: Duration,
        status: Option<u16>,
    ) {
        let _ = (api_url, elapsed, status);
        self.write_json(LAST_ERROR_REQUEST, &strip_reasoning_text(request));
    }

    fn write_json(&self, filename: &str, value: &Value) {
        match serde_json::to_string_pretty(value) {
            Ok(text) => self.write_text(filename, &text),
            Err(error) => eprintln!(
                "[Horst DEBUG] request debug JSON could not be serialized: {error}"
            ),
        }
    }

    fn write_text(&self, filename: &str, content: &str) {
        let path = self.debug_path(filename);
        if let Err(error) = atomic_write(&path, content.as_bytes()) {
            eprintln!("[Horst DEBUG] could not write {}: {}", path.display(), error);
        }
    }
}

/// Kopie des Requests ohne Denktext: jedes `REASONING_TEXT_FIELDS`-Feld raus, dafür pro
/// Objekt nur die Zeichenzahl (`reasoning_chars`) — die reicht, um eine leere Antwort oder
/// eine Denk-Schleife zu beurteilen, ohne den Denktext zu speichern. Der Request selbst
/// (also was tatsächlich ans Modell ging) bleibt sonst unverändert, inklusive der
/// Reasoning-EINSTELLUNGEN (`reasoning`, `reasoning_effort`, `chat_template_kwargs`).
fn strip_reasoning_text(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut copy = serde_json::Map::with_capacity(map.len());
            let mut chars = 0usize;
            for (key, item) in map {
                if REASONING_TEXT_FIELDS.contains(&key.as_str()) {
                    chars += reasoning_text_chars(item);
                    continue;
                }
                copy.insert(key.clone(), strip_reasoning_text(item));
            }
            if chars > 0 {
                copy.insert("reasoning_chars".to_string(), Value::from(chars));
            }
            Value::Object(copy)
        }
        Value::Array(items) => Value::Array(items.iter().map(strip_reasoning_text).collect()),
        other => other.clone(),
    }
}

/// Zeichenzahl eines Denktext-Felds (String-Form, oder Provider-Objekt-/Array-Form).
fn reasoning_text_chars(value: &Value) -> usize {
    match value {
        Value::String(text) => text.chars().count(),
        Value::Array(items) => items.iter().map(reasoning_text_chars).sum(),
        Value::Object(map) => map.values().map(reasoning_text_chars).sum(),
        _ => 0,
    }
}

/// Letzte `max` Zeichen eines Textes (für kleine Debug-Dumps). Schneidet an Zeichengrenzen.
fn tail_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - max).collect();
    format!("…[gekürzt auf die letzten {max} Zeichen]\n{tail}")
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;

    if path.exists() {
        fs::remove_file(path)?;
    }
    fs::rename(tmp, path)
}

fn unix_timestamp_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn format_error_chain(error: &(dyn StdError + 'static)) -> String {
    let mut lines = Vec::new();
    let mut current = Some(error);
    let mut depth = 0usize;

    while let Some(item) = current {
        lines.push(format!("  {depth}: {item}"));
        current = item.source();
        depth += 1;
    }

    lines.join("\n")
}
