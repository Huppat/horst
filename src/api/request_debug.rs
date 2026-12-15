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
// Jetzt 500 KB: eine Runde kostet hier so viel, wie der Kontext groß ist (bei einem
// neunstündigen Task waren das ~66 KB pro Runde) — bei 300 KB passen also nur vier Runden
// ins Protokoll, und von einem langen Task bleiben vier Runden = zwei Minuten übrig.
// Für den ZEITLICHEN ABLAUF ist deshalb das Delta-Protokoll darunter zuständig; diese Datei
// bleibt der Volldump für die Frage "was ist genau ans Modell gegangen" (Provider-Dialekt).
const RECENT_LOG: &str = "horst_llm_recent.jsonl";
const MAX_RECENT_LOG_BYTES: usize = 500_000;

// Delta-Protokoll: pro Runde nur die Nachrichten, die seit der letzten Runde dazugekommen
// sind, plus die Antwort. Der Volldump oben wiederholt bei jeder Runde die komplette
// Historie — seine Größe wächst damit quadratisch mit der Rundenzahl, und ein langer Task
// kostet schnell 25 MB, ohne dass man mehr Ablauf davon hat. Mit Deltas wächst die Datei
// linear: 5 MB Deckel reichen für einen mehrtägigen Task komplett.
// Erste Runde (und jede Runde nach einer Kontext-Verdichtung oder geänderten Tools) wird
// als Volldump geschrieben, damit die Datei für sich allein lesbar bleibt.
const DELTA_LOG: &str = "horst_llm_delta.jsonl";
const MAX_DELTA_LOG_BYTES: usize = 5_000_000;

// Rollierendes FEHLER-Protokoll: jeder Fehlschlag als eigene Zeile, nichts wird
// überschrieben. Die LAST_*-Dateien oben halten jeweils nur den LETZTEN Fehler — bei einer
// Serie von Fehlschlägen (leere Modellantworten, fehlgeschlagene Neuversuche, Kürzung nach
// Kontext-Überlauf) war also immer genau einer nachvollziehbar, und Fehlschläge, die nie
// einen Request ans Modell auslösen, standen gar nicht auf der Platte.
const ERROR_LOG: &str = "horst_llm_fehler.jsonl";
const MAX_ERROR_LOG_BYTES: usize = 200_000;

/// Kennzeichnet die Aufrufart: Systemtext der ersten Nachricht plus Werkzeugzahl. Reicht,
/// um die wiederkehrenden Nebenaufrufe eines Tasks von der Hauptrunde zu trennen.
fn aufrufart(messages: &[Value], werkzeuge: usize) -> String {
    let system = messages
        .first()
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("(kein Text)")
        .chars()
        .take(120)
        .collect::<String>();
    format!("{werkzeuge}|{system}")
}

/// Setzt die alte Historie die neue wörtlich fort? Nach einer Kontext-Verdichtung ist sie
/// es nicht mehr — dann wird die Runde als Volldump geschrieben, damit das Delta-Protokoll
/// ab dieser Stelle wieder für sich allein lesbar ist.
fn fortsetzung(alte: &[Value], neue: &[Value]) -> bool {
    neue.len() > alte.len() && neue[..alte.len()] == *alte
}

/// Felder, in denen der Request DENKTEXT mit sich führt (seit dem Zwei-Runden-Echo in
/// `ModelHistory::keep_recent_reasoning`). Werden aus jeder Debug-Datei entfernt.
/// Die Request-EINSTELLUNGEN (`reasoning`, `reasoning_effort`, `chat_template_kwargs`)
/// bleiben dagegen erhalten — die sind gerade für Dialekt-Probleme interessant.
const REASONING_TEXT_FIELDS: [&str; 2] = ["reasoning_content", "reasoning_details"];

#[derive(Debug)]
pub struct RequestDebugLogger {
    workspace: PathBuf,
    /// Die `messages` und `tools` der zuletzt protokollierten Runde **pro Aufrufart** —
    /// Basis für das Delta-Protokoll, in der **rohen** Fassung (mit Denktext-Feldern). Pro Aufrufart, weil die Runden eines Tasks sich
    /// abwechseln: die Hauptrunde führt den ganzen Verlauf mit, der Faktenfilter und die
    /// Abschluss-Prüfung schicken zwei Nachrichten ohne Tools. Über eine gemeinsame Basis
    /// wäre jede Ablösung keine Fortsetzung und jede Zeile ein Volldump.
    /// Nach einem Neustart ist eine Art unbekannt: ihre erste Runde wird als Volldump
    /// geschrieben.
    vorher: std::sync::Mutex<std::collections::HashMap<String, Vergleichsbasis>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Vergleichsbasis {
    messages: Vec<Value>,
    tools: Vec<Value>,
}

impl RequestDebugLogger {
    pub fn new(workspace: impl AsRef<Path>) -> Self {
        Self {
            workspace: workspace.as_ref().to_path_buf(),
            vorher: std::sync::Mutex::new(std::collections::HashMap::new()),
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
        self.write_error_event(
            "Modellantwort vom Parser abgelehnt",
            serde_json::json!({
                "datei": LAST_INVALID_RESPONSE,
                "antwort_auszug": tail_chars(response_debug, MAX_DUMP_CHARS),
            }),
        );
        self.print_error_location();
    }

    /// Einen Fehlschlag als eigene Zeile im rollierenden Fehler-Protokoll — zusätzlich zu
    /// den LAST_*-Dateien, die nur den letzten Fehler behalten. Auch für Fehlschläge, die
    /// nie einen Request ans Modell auslösen (verschluckter Neuversuch, endgültig leere
    /// Antwort, Kürzung ohne Effekt). `details` bringt der Aufrufer mit; Denktext gehört
    /// nicht hinein, nur seine Zeichenzahl.
    pub fn write_error_event(&self, art: &str, details: Value) {
        if !ENABLED {
            return;
        }
        let Ok(zeile) = serde_json::to_string(&serde_json::json!({
            "timestamp_unix_ms": unix_timestamp_ms(),
            "art": art,
            "details": details,
        })) else {
            eprintln!("[Horst DEBUG] Fehler-Protokoll-Zeile konnte nicht serialisiert werden");
            return;
        };
        if let Err(error) = self.append_and_trim(ERROR_LOG, &zeile, MAX_ERROR_LOG_BYTES) {
            eprintln!(
                "[Horst DEBUG] could not update {}: {}",
                self.debug_path(ERROR_LOG).display(),
                error
            );
        }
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
        self.write_error_event(
            "Transportfehler",
            serde_json::json!({
                "api_url": api_url,
                "phase": "send",
                "elapsed_ms": elapsed.as_millis(),
                "zeitüberschreitung": error.is_timeout(),
                "verbindung": error.is_connect(),
                "status": format!("{:?}", error.status()),
                "fehler": error.to_string(),
                "kette": format_error_chain(error),
            }),
        );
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
        self.write_error_event(
            "Antwortfehler",
            serde_json::json!({
                "api_url": api_url,
                "phase": phase,
                "elapsed_ms": elapsed.as_millis(),
                "http_status": status,
                "details": details,
                "antwort_auszug": tail_chars(response_body.unwrap_or("(nicht verfügbar)"), MAX_DUMP_CHARS),
            }),
        );
        self.print_error_location();
    }

    /// Jede Runde (Erfolg oder Fehler) als eine JSON-Zeile an das rollierende
    /// Protokoll anhängen. `response` ist bereits das fertige Ergebnis-Objekt
    /// (Modellantwort ODER Fehlerbeschreibung) — roh, ohne Kürzung.
    ///
    /// Geschrieben werden zwei Dateien: der Volldump (`horst_llm_recent.jsonl`, komplette
    /// Anfrage — für Provider-Dialekt und „was ging genau raus") und das Delta-Protokoll
    /// (`horst_llm_delta.jsonl`, nur die neu dazugekommenen Nachrichten — für den Ablauf
    /// eines langen Tasks über Stunden).
    pub fn log_round(&self, request: &Value, response: &Value) {
        if !ENABLED {
            return;
        }
        let zeit = unix_timestamp_ms();
        let request_ohne_denktext = strip_reasoning_text(request);
        let Ok(voll) = serde_json::to_string(&serde_json::json!({
            "timestamp_unix_ms": zeit,
            "request": request_ohne_denktext,
            "response": response,
        })) else {
            eprintln!("[Horst DEBUG] recent-log line could not be serialized");
            return;
        };
        if let Err(error) = self.append_and_trim(
            RECENT_LOG,
            &voll,
            MAX_RECENT_LOG_BYTES,
        ) {
            eprintln!(
                "[Horst DEBUG] could not update {}: {}",
                self.debug_path(RECENT_LOG).display(),
                error
            );
        }

        let delta = self.delta_zelle(request, &request_ohne_denktext, response, zeit);
        if let Err(error) = self.append_and_trim(
            DELTA_LOG,
            &delta,
            MAX_DELTA_LOG_BYTES,
        ) {
            eprintln!(
                "[Horst DEBUG] could not update {}: {}",
                self.debug_path(DELTA_LOG).display(),
                error
            );
        }
    }

    /// Eine Zeile für das Delta-Protokoll: `modus: "delta"` mit nur den Nachrichten, die
    /// seit der letzten Runde dazugekommen sind — oder `modus: "voll"` mit der ganzen
    /// Anfrage, wenn die Historie sich nicht mehr fortsetzt (Kontext-Verdichtung, andere
    /// Tools, erster Aufruf nach einem Neustart).
    ///
    /// Verglichen wird der **rohe** Request, geschrieben wird der ohne Denktext. Über den
    /// gekürzten würde jede Runde zum Volldump: `strip_reasoning_text` hinterlässt
    /// `reasoning_chars` an der Nachricht, der Verlauf trägt den Denktext aber nur eine
    /// Runde lang — in der nächsten fehlt das Feld an derselben Nachricht wieder, die
    /// Historie ist dann keine wörtliche Fortsetzung mehr. Gemessen am Pagoden-Lauf
    /// (2026-11-23): 127 von 129 Runden als Volldump, 4,4 MB für 40 Minuten.
    fn delta_zelle(
        &self,
        request_roh: &Value,
        request_ohne: &Value,
        response: &Value,
        zeit: u128,
    ) -> String {
        let basis = Vergleichsbasis {
            messages: request_roh
                .get("messages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            tools: request_roh
                .get("tools")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        };
        // Geschrieben wird immer die gekürzte Fassung — Denktext landet nirgends auf der Platte.
        let messages = request_ohne
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let tools = request_ohne
            .get("tools")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // Wer ruft hier? Die erste Nachricht (der Systemtext) plus die Werkzeugzahl trennen
        // Hauptrunde, Faktenfilter und Abschluss-Prüfung sauber voneinander.
        let art = aufrufart(&messages, tools.len());
        let vorher = self
            .vorher
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&art)
            .cloned();
        let neu = match vorher {
            // Fortsetzung nur, wenn die alte Historie ein wörtlicher Anfang der neuen ist.
            Some(alte) if alte.tools == basis.tools && fortsetzung(&alte.messages, &basis.messages) => {
                let zelle = serde_json::json!({
                    "timestamp_unix_ms": zeit,
                    "modus": "delta",
                    "neue_nachrichten": &messages[alte.messages.len()..],
                    "nachrichten_im_kontext": messages.len(),
                    "response": response,
                });
                self.vorher
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(art, basis);
                serde_json::to_string(&zelle).unwrap_or_default()
            }
            _ => {
                let zelle = serde_json::json!({
                    "timestamp_unix_ms": zeit,
                    "modus": "voll",
                    "request": request_ohne,
                    "response": response,
                });
                self.vorher
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(art, basis);
                serde_json::to_string(&zelle).unwrap_or_default()
            }
        };
        if neu.is_empty() {
            // Serialisierung fehlgeschlagen — Volldump als Ausweg, damit nichts fehlt.
            serde_json::to_string(&serde_json::json!({
                "timestamp_unix_ms": zeit,
                "modus": "voll",
                "request": request_ohne,
                "response": response,
            }))
            .unwrap_or_else(|_| String::from("{\"modus\":\"voll\",\"fehler\":\"Serialisierung fehlgeschlagen\"}"))
        } else {
            neu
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

    /// Zeile anhängen und die ältesten Zeilen verwerfen, bis die Datei wieder unter den
    /// Deckel passt.
    fn append_and_trim(
        &self,
        dateiname: &str,
        new_line: &str,
        max_bytes: usize,
    ) -> std::io::Result<()> {
        let path = self.debug_path(dateiname);
        let existing = fs::read_to_string(&path).unwrap_or_default();

        let mut lines: Vec<&str> = existing.lines().collect();
        lines.retain(|line| !line.trim().is_empty());
        lines.push(new_line);

        // Älteste Zeilen verwerfen, bis die Gesamtgröße wieder unter den Deckel passt.
        let mut total: usize = lines.iter().map(|l| l.len() + 1).sum();
        let mut start = 0;
        while total > max_bytes && start < lines.len() - 1 {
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
