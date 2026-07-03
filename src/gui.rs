//! GUI-Steuerung über AT-SPI (Accessibility, läuft auf dem a11y-D-Bus).
//!
//! Ermöglicht Horst, grafische Dialogfenster zu bedienen: Bedienelemente per Name lesen
//! und per Nummer anklicken/befüllen — ohne Pixel-Koordinaten zu raten. Der eigentliche
//! Zugriff läuft über einen kleinen Python-Helfer (pyatspi/gi), weil das rohe
//! AT-SPI-D-Bus-Protokoll zu kleinteilig zum Direktbedienen ist.
//!
//! Nur X11/GTK-typische Apps mit Accessibility-Unterstützung (yad, apt-Installer,
//! die meisten normalen Programme). Fehlt der Helfer oder Python-gi, kommt eine klare
//! Fehlermeldung statt eines Absturzes.

use std::path::PathBuf;
use std::process::Command;

/// Der getestete AT-SPI-Helfer, zur Laufzeit neben die anderen Daten geschrieben.
const HELPER_SCRIPT: &str = include_str!("horst_atspi.py");

fn helper_path() -> PathBuf {
    crate::config::data_dir().join("horst_atspi.py")
}

/// Schreibt den Helfer bei jedem Start neu (damit Updates ankommen) und stellt sicher,
/// dass die Accessibility-Bridge aktiv ist. Best effort.
pub fn ensure_helper() {
    let path = helper_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, HELPER_SCRIPT);
    ensure_accessibility_enabled();
}

/// Aktiviert die GTK-Accessibility-Bridge (`toolkit-accessibility`). Ohne sie registrieren
/// sich GTK-Programme gar nicht erst im AT-SPI-Baum — GUI-Steuerung wäre dann prinzipiell
/// unmöglich, weil die Fenster für Horsti unsichtbar bleiben. Auf den meisten Desktops
/// (und bei fast jedem Linux-Neuling) ist die Einstellung standardmäßig aus.
///
/// Wirkt für ab jetzt gestartete Programme. Best effort: setzt beide gebräuchlichen
/// Schemata (GNOME + Cinnamon); ein fehlendes Schema schlägt still fehl.
fn ensure_accessibility_enabled() {
    for schema in ["org.gnome.desktop.interface", "org.cinnamon.desktop.interface"] {
        let already_on = Command::new("gsettings")
            .args(["get", schema, "toolkit-accessibility"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "true")
            .unwrap_or(false);
        if !already_on {
            let _ = Command::new("gsettings")
                .args(["set", schema, "toolkit-accessibility", "true"])
                .output();
        }
    }
}

/// Ruft den Helfer mit einem Unterbefehl auf und gibt seine Ausgabe zurück.
fn run_helper(args: &[&str]) -> String {
    let path = helper_path();
    if !path.exists() {
        ensure_helper();
    }
    let mut cmd = Command::new("python3");
    cmd.arg(&path).args(args);
    match cmd.output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let text = stdout.trim();
            if !text.is_empty() {
                text.to_string()
            } else {
                let stderr = String::from_utf8_lossy(&out.stderr);
                // Typischer Fall: python3-gi / Atspi fehlt.
                if stderr.contains("No module named") || stderr.contains("Namespace") {
                    "FEHLER: Die Accessibility-Anbindung fehlt auf dem System \
                    (python3-gi + gir1.2-atspi-2.0). Ohne sie kann ich keine Fenster bedienen."
                        .to_string()
                } else {
                    format!("FEHLER: GUI-Helfer lieferte keine Ausgabe. {}", stderr.trim())
                }
            }
        }
        Err(e) => format!("FEHLER: GUI-Helfer konnte nicht gestartet werden: {e}"),
    }
}

/// Bedienelemente des aktiven Fensters (oder eines per Name gesuchten) auflisten.
pub fn read_window(window: Option<&str>) -> String {
    match window {
        Some(w) => run_helper(&["read", "--window", w]),
        None => run_helper(&["read"]),
    }
}

/// Element mit der Nummer `n` anklicken (aus der zuletzt gelesenen Liste).
pub fn click_element(n: u64, window: Option<&str>) -> String {
    let ns = n.to_string();
    match window {
        Some(w) => run_helper(&["click", &ns, "--window", w]),
        None => run_helper(&["click", &ns]),
    }
}

/// Text in das Textfeld mit der Nummer `n` schreiben.
pub fn type_into(n: u64, text: &str, window: Option<&str>) -> String {
    let ns = n.to_string();
    match window {
        Some(w) => run_helper(&["type", &ns, text, "--window", w]),
        None => run_helper(&["type", &ns, text]),
    }
}
