//! Startet das autarke LLM-Server-Setup-Skript (llama.cpp + Modell) — komplett
//! ohne KI-Beteiligung, übersteht damit jedes Cloud-Kontingent-Limit.

const SETUP_SCRIPT: &str = include_str!("horsti_llm_server_setup.sh");

fn setup_script_path() -> std::path::PathBuf {
    crate::config::data_dir().join("horsti_llm_server_setup.sh")
}

/// Schreibt das Setup-Skript bei jedem Start neu (damit Updates ankommen). Best effort.
pub fn ensure_setup_script() {
    let path = setup_script_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&path, SETUP_SCRIPT).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
}

/// Startet das Setup-Skript sichtbar in einem Terminalfenster (sudo fragt dort nach
/// dem Passwort). Komplett ohne KI — übersteht damit auch jedes Cloud-Limit.
pub fn run_setup_in_terminal() -> Result<(), String> {
    ensure_setup_script();
    crate::terminal_launch::run_script_in_terminal(&setup_script_path())
}
