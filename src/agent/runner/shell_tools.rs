//! Shell-Werkzeug: Befehle ausführen. Variante B (kein Approval außer bei wichtigen
//! Befehlen), harte Sicherheitssperren, sudo per gemerktem Passwort über stdin.

use serde_json::Value;
use std::sync::Arc;
use tracing::info;

use super::Runner;
use crate::safety;
use crate::shell::manager::ShellManager;

impl Runner {
    pub(super) async fn execute_shell(&mut self, args: &Value) -> String {
        // Pflichtfelder "command"/"reason" sind bereits durch den Validierungs-Funnel geprüft.
        let command = args["command"].as_str().unwrap_or("").trim().to_string();
        let mut reason = args["reason"].as_str().unwrap_or("").to_string();

        let uses_sudo = safety::command_uses_sudo(&command);

        // Einsteiger-Hinweis: braucht der Befehl Administrator-Rechte?
        if uses_sudo {
            reason.push_str("\n⚠️ Dieser Befehl braucht Administrator-Rechte (sudo).");
        }

        // Harte Safety-Checks
        if safety::is_forbidden_root_delete(&command) {
            return "FEHLER: Dieser Befehl ist gesperrt (würde das gesamte Dateisystem löschen).".to_string();
        }
        if safety::is_forbidden_session_killer(&command) {
            return "FEHLER: Dieser Befehl ist gesperrt (würde die Benutzersitzung beenden).".to_string();
        }
        if safety::is_forbidden_llama_kill(&command) {
            return "FEHLER: Dieser Befehl ist gesperrt (würde den KI-Server stoppen).".to_string();
        }

        // Variante B: direkt ausführen — Nachfrage nur bei wichtigen Befehlen
        // (Software installieren/entfernen, Datenträger-Eingriffe).
        if safety::command_needs_confirmation(&command) {
            match self.request_approval(command.clone(), reason).await {
                Ok(true) => {}
                Ok(false) => return "Nutzer hat den Befehl abgelehnt.".to_string(),
                Err(e) => return e,
            }
            info!("Wichtiger Befehl genehmigt: {command}");
        } else {
            info!("Befehl ohne Nachfrage ausgeführt: {command}");
        }

        // sudo: Passwort einmal holen und über stdin einreichen, damit sudo nicht an
        // einer fehlenden Terminal-Eingabe hängt.
        if uses_sudo {
            let pw = match self.ensure_sudo_password().await {
                Some(p) => p,
                None => return "FEHLER: Kein Administrator-Passwort eingegeben — Befehl nicht ausgeführt.".to_string(),
            };
            let sudo_command = command.replace("sudo ", "sudo -S -p '' ");
            return self.run_with_sudo_password(&sudo_command, &pw);
        }

        // Normale Ausführung
        let shell = ShellManager::new("bash".to_string());
        let abort = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let skip = Arc::new(std::sync::atomic::AtomicBool::new(false));

        match shell.run_command_interruptible(&command, Some(&self.workspace), skip, abort, self.config.cdp_timeout_secs.max(30)) {
            Ok(output) => {
                let mut result = String::new();
                if !output.stdout.is_empty() {
                    result.push_str(&output.stdout);
                }
                if !output.stderr.is_empty() {
                    if !result.is_empty() {
                        result.push('\n');
                    }
                    result.push_str(&output.stderr);
                }
                if result.is_empty() {
                    result = format!("Befehl abgeschlossen (Exit-Code {})", output.status);
                }
                result
            }
            Err(e) => format!("FEHLER beim Ausführen: {e}"),
        }
    }

    /// Führt einen sudo-Befehl aus und reicht das Passwort über stdin ein (sudo -S).
    /// Bei falschem Passwort wird das gemerkte verworfen, damit beim nächsten Mal neu
    /// gefragt wird.
    fn run_with_sudo_password(&self, command: &str, password: &str) -> String {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let mut child = match Command::new("/usr/bin/bash")
            .arg("-c")
            .arg(command)
            .current_dir(&self.workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => return format!("FEHLER beim Ausführen: {e}"),
        };

        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{password}");
        }

        let output = match child.wait_with_output() {
            Ok(o) => o,
            Err(e) => return format!("FEHLER beim Ausführen: {e}"),
        };

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        // Falsches Passwort? Gemerktes verwerfen → nächstes Mal wird neu gefragt.
        if stderr.contains("Sorry, try again")
            || stderr.contains("incorrect password")
            || stderr.contains("incorrect password attempt")
        {
            *self.sudo_password.lock().unwrap() = None;
            return "FEHLER: Das Administrator-Passwort war falsch. Bitte erneut versuchen.".to_string();
        }

        let mut result = String::new();
        if !stdout.is_empty() {
            result.push_str(&stdout);
        }
        if !stderr.trim().is_empty() {
            if !result.is_empty() {
                result.push('\n');
            }
            result.push_str(&stderr);
        }
        if result.is_empty() {
            result = format!("Befehl abgeschlossen (Exit-Code {})", output.status.code().unwrap_or(-1));
        }
        result
    }
}
