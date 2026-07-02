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

/// Zählt eine Datei als "ausführbarer Code", für den nach dem Schreiben eine
/// Verifikation (Ausführen/Kompilieren) erwartet wird. HTML/CSS/JSON/Markdown
/// zählen bewusst nicht — die kann man nicht sinnvoll per run_shell "starten".
pub fn is_runnable_code_file(requested_path: &str) -> bool {
    const CODE_EXTENSIONS: &[&str] = &[
        "py", "js", "mjs", "cjs", "ts", "sh", "bash", "rs", "c", "cpp", "cc", "h", "hpp",
        "java", "go", "php", "rb", "pl", "lua",
    ];
    Path::new(requested_path.trim())
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| CODE_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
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

#[cfg(test)]
mod tests {
    use super::{check_syntax, is_runnable_code_file};
    use std::path::PathBuf;

    fn write_temp(name: &str, content: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("horst_syntax_check_tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn valid_and_invalid_bash() {
        let good = write_temp("good.sh", "echo hallo\n");
        assert_eq!(check_syntax(&good), Some(Ok(())));

        let bad = write_temp("bad.sh", "if [ true ; then\necho kaputt\n");
        match check_syntax(&bad) {
            Some(Err(msg)) => assert!(!msg.is_empty()),
            other => panic!("Bash-Syntaxfehler nicht erkannt: {other:?}"),
        }
    }

    #[test]
    fn valid_and_invalid_json() {
        let good = write_temp("good.json", "{\"a\": 1}");
        assert_eq!(check_syntax(&good), Some(Ok(())));

        let bad = write_temp("bad.json", "{\"a\": }");
        assert!(matches!(check_syntax(&bad), Some(Err(_))));
    }

    #[test]
    fn python_check_if_available() {
        if !std::process::Command::new("python3").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
            return; // python3 fehlt → Test überspringen
        }
        let good = write_temp("good.py", "def f():\n    return 1\n");
        assert_eq!(check_syntax(&good), Some(Ok(())));

        let bad = write_temp("bad.py", "def f(:\n");
        assert!(matches!(check_syntax(&bad), Some(Err(_))));
    }

    #[test]
    fn node_check_if_available() {
        if !std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
            return; // node fehlt → Test überspringen
        }
        let good = write_temp("good.js", "const a = 1;\n");
        assert_eq!(check_syntax(&good), Some(Ok(())));

        let bad = write_temp("bad.js", "const a = {;\n");
        assert!(matches!(check_syntax(&bad), Some(Err(_))));
    }

    #[test]
    fn unknown_extension_is_skipped() {
        let file = write_temp("readme.md", "# Hallo");
        assert_eq!(check_syntax(&file), None);
    }

    #[test]
    fn runnable_code_detection() {
        assert!(is_runnable_code_file("spiel.py"));
        assert!(is_runnable_code_file("ordner/app.JS"));
        assert!(is_runnable_code_file("skript.sh"));
        assert!(!is_runnable_code_file("index.html"));
        assert!(!is_runnable_code_file("daten.json"));
        assert!(!is_runnable_code_file("README.md"));
        assert!(!is_runnable_code_file("ohne_endung"));
    }
}
