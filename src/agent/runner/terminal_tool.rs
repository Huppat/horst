//! Werkzeug für Befehle, die echte interaktive Terminal-Eingabe brauchen (z.B. `smbpasswd`,
//! das Passwort-Eingabe von der Tastatur erwartet und sich nicht per Pipe füttern lässt —
//! live beobachtet am 2026-07-11: das Modell behauptete wiederholt, das Passwort geändert zu
//! haben, obwohl `smbpasswd` ohne Terminal nur mit einem Fehler abbricht). Öffnet ein
//! sichtbares Terminalfenster, lässt den Nutzer selbst tippen, und meldet nach Abschluss den
//! Exit-Code zurück. Das Fenster schließt sich automatisch, sobald der Befehl fertig ist.

use serde_json::Value;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::time::{Duration, Instant};

use super::Runner;
use crate::safety;
use crate::terminal_launch;

/// Obergrenze, wie lange auf die Nutzer-Eingabe im Terminal gewartet wird, bevor der
/// Werkzeug-Aufruf mit einer Zeitüberschreitung zurückkehrt (großzügig bemessen, da ein
/// Passwort tippen länger dauern kann als ein normaler Shell-Befehl).
const INTERACTIVE_TIMEOUT_SECS: u64 = 300;
const POLL_INTERVAL_MS: u64 = 500;

/// Eindeutiges, aufräumendes Temp-Verzeichnis für Skript + Ergebnis-Datei — gleiches Muster
/// wie `AskpassGuard` in shell_tools.rs.
struct InteractiveTerminalGuard {
    dir: std::path::PathBuf,
}

impl InteractiveTerminalGuard {
    fn new() -> std::io::Result<Self> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let unique = format!(
            "horst-interactive-{}-{}",
            std::process::id(),
            crate::web::cdp_search::unique_session_id()
        );
        let dir = base.join(unique);
        std::fs::create_dir_all(&dir)?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        Ok(Self { dir })
    }

    fn script_path(&self) -> std::path::PathBuf {
        self.dir.join("run.sh")
    }

    fn result_path(&self) -> std::path::PathBuf {
        self.dir.join("result")
    }
}

impl Drop for InteractiveTerminalGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Runner {
    pub(super) async fn execute_interactive_terminal(&mut self, args: &Value) -> String {
        let command = args["command"].as_str().unwrap_or("").trim().to_string();

        // Dieselben harten Sperren wie run_shell — das Terminal-Fenster ist kein
        // Schlupfloch für Befehle, die sonst blockiert würden.
        if safety::is_forbidden_root_delete(&command) {
            return "FEHLER: Dieser Befehl ist gesperrt (würde das gesamte Dateisystem löschen).".to_string();
        }
        if safety::is_forbidden_session_killer(&command) {
            return "FEHLER: Dieser Befehl ist gesperrt (würde die Benutzersitzung beenden).".to_string();
        }
        if safety::is_forbidden_llama_kill(&command) {
            return "FEHLER: Dieser Befehl ist gesperrt (würde den KI-Server stoppen).".to_string();
        }

        let guard = match InteractiveTerminalGuard::new() {
            Ok(g) => g,
            Err(e) => return format!("FEHLER: Konnte kein temporäres Verzeichnis anlegen: {e}"),
        };

        let script_path = guard.script_path();
        let result_path = guard.result_path();
        {
            let mut f = match std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o700)
                .open(&script_path)
            {
                Ok(f) => f,
                Err(e) => return format!("FEHLER: Konnte Skript nicht anlegen: {e}"),
            };
            let script = format!("#!/bin/bash\n{command}\necho $? > {}\n", result_path.display());
            if let Err(e) = f.write_all(script.as_bytes()) {
                return format!("FEHLER: Konnte Skript nicht schreiben: {e}");
            }
        }

        let pid = match terminal_launch::run_script_in_terminal(&script_path) {
            Ok(pid) => pid,
            Err(e) => return format!("FEHLER: {e}"),
        };
        // Registrieren, damit "Verlauf löschen" / stop_background das Fenster auch
        // dann noch findet und schließen kann, wenn der Runner-Task selbst längst
        // nicht mehr auf ein Ergebnis wartet (z.B. nach Timeout oder Verlaufslöschung).
        crate::shell::background::register_background_task(
            command.clone(),
            self.workspace.clone(),
            pid,
            script_path.clone(),
            "gui".to_string(),
        );

        let start = Instant::now();
        loop {
            if self.task_abort.load(std::sync::atomic::Ordering::Relaxed) {
                return "Abgebrochen.".to_string();
            }
            if let Ok(content) = std::fs::read_to_string(&result_path) {
                let code = content.trim();
                return if code == "0" {
                    "Befehl im Terminal-Fenster abgeschlossen (Exit-Code 0). Fenster hat sich \
                        automatisch geschlossen."
                        .to_string()
                } else {
                    format!(
                        "Befehl im Terminal-Fenster beendet mit Exit-Code {code}. Fenster hat \
                        sich automatisch geschlossen."
                    )
                };
            }
            if start.elapsed() > Duration::from_secs(INTERACTIVE_TIMEOUT_SECS) {
                return format!(
                    "Zeitüberschreitung: Nach {INTERACTIVE_TIMEOUT_SECS}s kein Ergebnis vom \
                    Terminal-Fenster erhalten. Wurde der Befehl dort abgeschlossen, oder wurde \
                    das Fenster geschlossen, ohne fertig zu werden?"
                );
            }
            tokio::time::sleep(Duration::from_millis(POLL_INTERVAL_MS)).await;
        }
    }
}
