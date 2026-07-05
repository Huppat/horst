//! Automatische Syntax-Prüfung nach write_file/edit_file an Code-Dateien.
//!
//! Fängt kaputte Edits sofort im Tool-Ergebnis ab, statt sie erst beim (womöglich nie
//! erfolgenden) Ausführen auffallen zu lassen. Bewusst nur billige, reine Parser-Checks —
//! kein Kompilieren, keine Projektkontexte. Fehlt das jeweilige Prüfwerkzeug auf dem
//! System, wird still übersprungen (kein verwirrender Fehler für das Modell).

use std::path::Path;
use std::process::Command;

/// Zeichen-Obergrenze für die Fehlermeldung im Tool-Ergebnis.
const ERROR_MAX_CHARS: usize = 1500;

/// Prüft die Syntax einer Datei, falls es für ihren Typ einen billigen Check gibt.
/// `None` = kein Check verfügbar (unbekannter Typ oder Werkzeug fehlt),
/// `Some(Ok(()))` = Syntax in Ordnung, `Some(Err(msg))` = Fehler mit Meldung.
pub fn check_syntax(path: &Path) -> Option<Result<(), String>> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "py" => run_checker(
            "python3",
            &[
                "-c",
                "import ast,sys; ast.parse(open(sys.argv[1],encoding='utf-8').read(),sys.argv[1])",
                path.to_str()?,
            ],
        ),
        "js" | "mjs" | "cjs" => run_checker("node", &["--check", path.to_str()?]),
        "sh" | "bash" => run_checker("bash", &["-n", path.to_str()?]),
        "json" => Some(check_json(path)),
        _ => None,
    }
}

/// Führt ein Prüfwerkzeug aus. Startet es gar nicht erst (`None`), wenn das Programm
/// fehlt — nur ein echtes Prüf-Ergebnis zählt.
fn run_checker(program: &str, args: &[&str]) -> Option<Result<(), String>> {
    let output = match Command::new(program).args(args).output() {
        Ok(o) => o,
        Err(_) => return None, // Werkzeug nicht installiert → still überspringen
    };
    if output.status.success() {
        return Some(Ok(()));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let msg = if stderr.trim().is_empty() { stdout } else { stderr };
    Some(Err(msg.trim().chars().take(ERROR_MAX_CHARS).collect()))
}

/// JSON direkt in Rust parsen — kein Subprozess nötig.
fn check_json(path: &Path) -> Result<(), String> {
    let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str::<serde_json::Value>(&content)
        .map(|_| ())
        .map_err(|e| e.to_string())
}
