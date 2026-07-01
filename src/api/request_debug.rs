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
const LAST_ERROR_REQUEST: &str = "sancho_llm_request_last_error.json";
const LAST_ERROR: &str = "sancho_llm_error_last.txt";
const LAST_INVALID_RESPONSE: &str = "sancho_llm_response_last_invalid.txt";

/// Text-Dumps (Antwort-/Fehlertexte) auf die letzten N Zeichen kürzen.
const MAX_DUMP_CHARS: usize = 2000;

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

    fn print_error_location(&self) {
        eprintln!(
            "[Sancho DEBUG] LLM request debug written to {}",
            self.workspace.display()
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
        self.write_json(LAST_ERROR_REQUEST, request);
    }

    fn write_json(&self, filename: &str, value: &Value) {
        match serde_json::to_string_pretty(value) {
            Ok(text) => self.write_text(filename, &text),
            Err(error) => eprintln!(
                "[Sancho DEBUG] request debug JSON could not be serialized: {error}"
            ),
        }
    }

    fn write_text(&self, filename: &str, content: &str) {
        if let Err(error) = atomic_write(&self.workspace.join(filename), content.as_bytes()) {
            eprintln!(
                "[Sancho DEBUG] could not write {} in workspace {}: {}",
                filename,
                self.workspace.display(),
                error
            );
        }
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
