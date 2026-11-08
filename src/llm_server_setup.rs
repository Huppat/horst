//! Startet das autarke Einrichtungs-Skript für einen lokalen KI-Server (llama.cpp
//! + Modell) sichtbar in einem Terminalfenster — analog zu `nvidia.rs`.
//!
//! Ohne diesen Weg landet ein neuer Nutzer nach dem Willkommens-Dialog ohne
//! lokalen Server bei genau zwei Optionen: einen fremden Server (Ollama/LM
//! Studio) selbst besorgen, oder OpenRouter (Cloud, bezahlt). Horsti bringt mit
//! `horsti_llm_server_setup.sh` aber schon ein eigenes, komplett automatisches
//! Setup mit (Hardware erkennen, llama.cpp passend bauen, Modell laden) — das
//! muss als dritte, gleichwertige Option angeboten werden.
//!
//! Seit der Einrichtungsroutine (`einrichtung.rs`) diesen Weg geht, ruft nichts mehr hierher —
//! das alte Skript und dieses Modul bleiben aber bewusst liegen (E19: die neue Routine
//! überschreibt die alte nicht). Deshalb die Ruhe-erlaubend-Markierung: der tote Code ist
//! der Auftrag, nicht ein Versehen.
#![allow(dead_code)]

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

/// Startet das Setup-Skript sichtbar in einem Terminalfenster. Komplett ohne KI,
/// läuft also auch ohne konfigurierten Server/API-Key.
pub fn run_setup_in_terminal() -> Result<(), String> {
    ensure_setup_script();
    crate::terminal_launch::run_script_in_terminal(&setup_script_path()).map(|_pid| ())
}
