//! Gemeinsame Hilfsfunktion: ein Bash-Skript sichtbar in einem Terminalfenster
//! starten. Wird von allen autarken (KI-freien) Setup-Skripten genutzt
//! (NVIDIA-Treiber-Setup, LLM-Server-Setup) — Versuchskette gängiger
//! Terminal-Programme, das erste vorhandene gewinnt.

use std::path::Path;
use std::process::Command;

/// Startet das Skript sichtbar in einem Terminalfenster. Gibt bei Erfolg die PID des
/// gestarteten Terminal-Prozesses zurück (z.B. um ihn später als Hintergrundtask zu
/// registrieren und bei Bedarf gezielt zu beenden).
pub fn run_script_in_terminal(script: &Path) -> Result<u32, String> {
    let script = script.to_string_lossy();
    let attempts: &[(&str, Vec<String>)] = &[
        // Konkrete Terminals zuerst, jeweils mit ihrer eigenen korrekten
        // Aufrufkonvention. Ptyxis (GNOMEs neuer Standard, z.B. ab Ubuntu 26)
        // kennt kein klassisches "-e EIN-STRING" mehr — es würde den ganzen
        // String wörtlich als Programmnamen suchen und scheitern.
        ("ptyxis", vec!["--".into(), "bash".into(), script.to_string()]),
        ("gnome-terminal", vec!["--".into(), "bash".into(), script.to_string()]),
        ("mate-terminal", vec!["-e".into(), format!("bash {script}")]),
        ("xfce4-terminal", vec!["-e".into(), format!("bash {script}")]),
        ("konsole", vec!["-e".into(), "bash".into(), script.to_string()]),
        // Letzter Fallback: die distro-weite Alternative. Ihr genauer Dialekt ist
        // nicht bekannt (kann auf jedes der obigen oder etwas ganz anderes
        // zeigen) — deshalb nur als Notnagel, wenn keines der bekannten
        // Terminals gefunden wurde.
        ("x-terminal-emulator", vec!["-e".into(), format!("bash {script}")]),
    ];
    for (term, args) in attempts {
        if let Ok(child) = Command::new(term).args(args).spawn() {
            return Ok(child.id());
        }
    }
    Err(format!(
        "Kein Terminal-Programm gefunden. Bitte im Terminal von Hand ausführen: bash {script}"
    ))
}
