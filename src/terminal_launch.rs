//! Gemeinsame Hilfsfunktion: ein Bash-Skript sichtbar in einem Terminalfenster
//! starten. Wird von allen autarken (KI-freien) Setup-Skripten genutzt
//! (NVIDIA-Treiber-Setup, LLM-Server-Setup) — Versuchskette gängiger
//! Terminal-Programme, das erste vorhandene gewinnt.

use std::path::Path;
use std::process::Command;

pub fn run_script_in_terminal(script: &Path) -> Result<(), String> {
    let script = script.to_string_lossy();
    let attempts: &[(&str, Vec<String>)] = &[
        ("x-terminal-emulator", vec!["-e".into(), format!("bash {script}")]),
        ("gnome-terminal", vec!["--".into(), "bash".into(), script.to_string()]),
        ("mate-terminal", vec!["-e".into(), format!("bash {script}")]),
        ("xfce4-terminal", vec!["-e".into(), format!("bash {script}")]),
        ("konsole", vec!["-e".into(), "bash".into(), script.to_string()]),
    ];
    for (term, args) in attempts {
        if Command::new(term).args(args).spawn().is_ok() {
            return Ok(());
        }
    }
    Err(format!(
        "Kein Terminal-Programm gefunden. Bitte im Terminal von Hand ausführen: bash {script}"
    ))
}
