//! Startet die Einrichtungsroutine für eine frische Installation sichtbar in einem
//! Terminalfenster — Spiegelbild von `llm_server_setup.rs`.
//!
//! Der Unterschied: diese Routine richtet einen nagelneuen Rechner ein (Engine,
//! Modellordner, Bild-Erzeugung) und arbeitet die Antworten ab, die das
//! Installer-Fenster vorher gesammelt hat. Sie läuft komplett ohne KI, braucht also
//! keinen laufenden Server und keine Oberfläche.

const EINRICHTUNG_SCRIPT: &str = include_str!("horsti_einrichtung.sh");

/// Schreibt die Routine bei jedem Start neu (damit Updates ankommen) und gibt ihren
/// Pfad zurück. Best effort.
///
/// Dazu gehört die Umschalter-Vorlage: die Routine baut aus ihr den Umschalter für diese
/// Maschine, und der `--einrichtung`-Zweig läuft, bevor der normale Start (`main`) die
/// Vorlage legen würde.
pub fn ensure_script() -> std::path::PathBuf {
    let path = crate::config::data_dir().join("horsti_einrichtung.sh");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&path, EINRICHTUNG_SCRIPT).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    crate::flux_umschalter::ensure_vorlage();
    path
}

/// Startet die Einrichtung sichtbar in einem Terminalfenster. Gibt eine Meldung zurück,
/// wenn gar kein Terminal-Programm zu finden ist.
pub fn run_in_terminal() -> Result<(), String> {
    let path = ensure_script();
    crate::terminal_launch::run_script_in_terminal(&path).map(|_pid| ())
}
