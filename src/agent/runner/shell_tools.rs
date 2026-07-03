//! Shell-Werkzeug: Befehle ausführen. Variante B (kein Approval außer bei wichtigen
//! Befehlen), harte Sicherheitssperren, sudo per gemerktem Passwort über stdin.

use serde_json::Value;
use std::sync::Arc;
use tracing::info;

use super::Runner;
use crate::safety;
use crate::shell::manager::ShellManager;

/// Zeichen-Obergrenzen für Shell-Ausgaben (~8k Tokens gesamt bei 4 Zeichen/Token).
/// Anfang und Ende bleiben erhalten — Fehlermeldungen (Compiler, Tests) stehen fast
/// immer am Ende, der Anfang zeigt, was überhaupt lief. Die Mitte wird ersetzt.
const SHELL_OUTPUT_HEAD_CHARS: usize = 12_000;
const SHELL_OUTPUT_TAIL_CHARS: usize = 20_000;

/// Kappt überlange Shell-Ausgaben nach dem Kopf+Schwanz-Prinzip. Ausgaben unterhalb
/// der Gesamtgrenze kommen unverändert zurück.
fn cap_shell_output(s: String) -> String {
    let total = s.chars().count();
    if total <= SHELL_OUTPUT_HEAD_CHARS + SHELL_OUTPUT_TAIL_CHARS {
        return s;
    }
    let head: String = s.chars().take(SHELL_OUTPUT_HEAD_CHARS).collect();
    let tail: String = s.chars().skip(total - SHELL_OUTPUT_TAIL_CHARS).collect();
    let omitted = total - SHELL_OUTPUT_HEAD_CHARS - SHELL_OUTPUT_TAIL_CHARS;
    format!(
        "{head}\n[... {omitted} Zeichen ausgelassen — Ausgabe zu lang, Anfang und Ende \
        werden gezeigt ...]\n{tail}"
    )
}

/// Schreibt jeden sudo-Aufruf im Befehl auf `sudo -A` um — an Befehlspositionen
/// (Anfang, nach &&/||/;/|), nicht blind per Textersetzung (sonst würden auch
/// sudo-Erwähnungen in Argumenten oder Strings verändert). Idempotent.
fn force_askpass_sudo(command: &str) -> String {
    fn replace_token(input: &str, from: &str, to: &str) -> String {
        if from == "sudo " {
            if input.starts_with("sudo ") && !input.starts_with("sudo -A ") {
                return input.replacen(from, to, 1);
            }
            return input.to_string();
        }
        let already = from.replace("sudo ", "sudo -A ");
        if input.contains(&already) {
            return input.to_string();
        }
        input.replace(from, to)
    }

    let mut output = command.to_string();
    for (from, to) in [
        ("sudo ", "sudo -A "),
        ("&& sudo ", "&& sudo -A "),
        ("|| sudo ", "|| sudo -A "),
        ("; sudo ", "; sudo -A "),
        ("| sudo ", "| sudo -A "),
    ] {
        output = replace_token(&output, from, to);
    }
    output
}

/// Legt einen SUDO_ASKPASS-Helfer in einem privaten Temp-Verzeichnis an und räumt ihn
/// beim Drop wieder weg. Das Passwort liegt in einer 0600-Datei, das Skript (0700) gibt
/// sie aus — so belegt sudo weder stdin noch bekommt es das Passwort per Kommandozeile.
struct AskpassGuard {
    dir: std::path::PathBuf,
}

impl AskpassGuard {
    fn new(password: &str) -> std::io::Result<Self> {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        // Eindeutiges Verzeichnis im nutzereigenen Runtime-/Temp-Bereich.
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let unique = format!(
            "horst-askpass-{}-{}",
            std::process::id(),
            crate::web::cdp_search::unique_session_id()
        );
        let dir = base.join(unique);
        std::fs::create_dir_all(&dir)?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;

        // Passwort-Datei (0600).
        let pw_path = dir.join("pw");
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&pw_path)?;
            std::io::Write::write_all(&mut f, password.as_bytes())?;
        }

        // Askpass-Skript (0700): gibt genau die Passwort-Datei aus.
        let script_path = dir.join("askpass.sh");
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o700)
                .open(&script_path)?;
            std::io::Write::write_all(
                &mut f,
                format!("#!/bin/sh\ncat {}\n", pw_path.display()).as_bytes(),
            )?;
        }

        Ok(Self { dir })
    }

    fn script_path(&self) -> std::path::PathBuf {
        self.dir.join("askpass.sh")
    }
}

impl Drop for AskpassGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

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

        // sudo + Hintergrund (&) verträgt sich nicht: der sudo-Pfad reicht das Passwort
        // über stdin ein und wartet auf die Ausgabe-Pipes — ein Hintergrund-Daemon hält
        // die offen oder stirbt still (live beobachtet mit 'sudo ./FirewallGuard &').
        if uses_sudo && command.trim_end().ends_with('&') {
            return "FEHLER: Hintergrund-Ausführung (&) zusammen mit sudo wird nicht \
                unterstützt. Starte den Befehl ohne '&' im Vordergrund — oder ohne sudo, \
                wenn er im Hintergrund laufen soll."
                .to_string();
        }

        // sudo: Passwort holen und über einen SUDO_ASKPASS-Helfer einreichen. Das ist
        // robuster als stdin — sudo ruft den Helfer bei JEDEM Bedarf auf, auch bei
        // mehreren sudo-Aufrufen in einem Befehl oder wenn eine Pipe stdin belegt
        // (genau das scheiterte vorher: "sudo: kein Kennwort angegeben").
        if uses_sudo {
            let pw = match self.ensure_sudo_password().await {
                Some(p) => p,
                None => return "FEHLER: Kein Administrator-Passwort eingegeben — Befehl nicht ausgeführt.".to_string(),
            };
            let sudo_command = force_askpass_sudo(&command);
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
                // Exit-Code ≠ 0 klar als Fehler kennzeichnen — sonst sieht das Modell
                // eine stderr-Meldung als normales Ergebnis und behauptet Erfolg
                // (live beobachtet: dbus-send scheiterte, galt aber als "ausgeführt").
                if output.status != 0 {
                    return cap_shell_output(format!(
                        "FEHLER: Befehl fehlgeschlagen (Exit-Code {}):\n{result}",
                        output.status
                    ));
                }
                cap_shell_output(result)
            }
            Err(e) => format!("FEHLER beim Ausführen: {e}"),
        }
    }

    /// Führt einen sudo-Befehl aus und reicht das Passwort über einen SUDO_ASKPASS-Helfer
    /// ein. Bei falschem Passwort wird das gemerkte verworfen, damit beim nächsten Mal neu
    /// gefragt wird.
    fn run_with_sudo_password(&self, command: &str, password: &str) -> String {
        use std::process::{Command, Stdio};

        // Askpass-Helfer + Passwort in ein privates, nur für den Nutzer lesbares
        // Temp-Verzeichnis schreiben. sudo -A ruft das Skript auf, das das Passwort
        // aus der (0600-)Datei ausgibt. Beides wird nach dem Lauf wieder gelöscht.
        let askpass = match AskpassGuard::new(password) {
            Ok(g) => g,
            Err(e) => return format!("FEHLER: Askpass-Helfer konnte nicht angelegt werden: {e}"),
        };

        // Drei Stufen in einem Lauf:
        // 1. `sudo -A -v` validiert das Passwort SOFORT — ein falsches fliegt auf,
        //    bevor der eigentliche (womöglich lange) Befehl überhaupt startet.
        // 2. Der Befehl selbst (alle sudo bereits auf -A umgeschrieben).
        // 3. `sudo -K` invalidiert den Timestamp — kein nachwirkendes Root-Fenster.
        let script = format!(
            "sudo -A -v || exit 97\n{command}\nrc=$?\nsudo -K 2>/dev/null\nexit $rc"
        );

        let output = match Command::new("/usr/bin/bash")
            .arg("-c")
            .arg(&script)
            .current_dir(&self.workspace)
            .env("SUDO_ASKPASS", askpass.script_path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .and_then(|c| c.wait_with_output())
        {
            Ok(o) => o,
            Err(e) => return format!("FEHLER beim Ausführen: {e}"),
        };
        drop(askpass); // Passwort-Datei sofort entfernen

        // Exit 97 = die Vorab-Validierung selbst schlug fehl (Passwort falsch).
        if output.status.code() == Some(97) {
            *self.sudo_password.lock().unwrap() = None;
            return "FEHLER: Das Administrator-Passwort war falsch. Bitte erneut versuchen.".to_string();
        }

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
        let code = output.status.code().unwrap_or(-1);
        if result.is_empty() {
            result = format!("Befehl abgeschlossen (Exit-Code {code})");
        }
        if code != 0 {
            return cap_shell_output(format!(
                "FEHLER: Befehl fehlgeschlagen (Exit-Code {code}):\n{result}"
            ));
        }
        cap_shell_output(result)
    }
}

#[cfg(test)]
mod tests {
    use super::{cap_shell_output, force_askpass_sudo, SHELL_OUTPUT_HEAD_CHARS, SHELL_OUTPUT_TAIL_CHARS};

    #[test]
    fn rewrites_sudo_at_command_positions() {
        assert_eq!(force_askpass_sudo("sudo apt update"), "sudo -A apt update");
        assert_eq!(
            force_askpass_sudo("sudo apt update && sudo apt install -y x"),
            "sudo -A apt update && sudo -A apt install -y x"
        );
        assert_eq!(
            force_askpass_sudo("echo a | sudo tee /etc/x; sudo systemctl daemon-reload"),
            "echo a | sudo -A tee /etc/x; sudo -A systemctl daemon-reload"
        );
    }

    #[test]
    fn rewrite_is_idempotent_and_leaves_mentions_alone() {
        assert_eq!(force_askpass_sudo("sudo -A apt update"), "sudo -A apt update");
        // "sudo" als Argument/Erwähnung mitten im Text bleibt unangetastet.
        assert_eq!(force_askpass_sudo("echo 'nutze sudo apt'"), "echo 'nutze sudo apt'");
    }

    #[test]
    fn short_output_passes_through_untouched() {
        let s = "kurze Ausgabe\nmit zwei Zeilen".to_string();
        assert_eq!(cap_shell_output(s.clone()), s);
    }

    #[test]
    fn output_at_the_limit_is_not_capped() {
        let s = "x".repeat(SHELL_OUTPUT_HEAD_CHARS + SHELL_OUTPUT_TAIL_CHARS);
        assert_eq!(cap_shell_output(s.clone()), s);
    }

    #[test]
    fn long_output_keeps_head_and_tail() {
        // Anfang und Ende eindeutig markieren, Mitte als Füllmasse.
        let s = format!("ANFANG{}ENDE", "m".repeat(100_000));
        let out = cap_shell_output(s);
        assert!(out.starts_with("ANFANG"));
        assert!(out.ends_with("ENDE"));
        assert!(out.contains("Zeichen ausgelassen"));
        // Deutlich kleiner als das Original, in der Nähe der Zielgröße.
        assert!(out.chars().count() < SHELL_OUTPUT_HEAD_CHARS + SHELL_OUTPUT_TAIL_CHARS + 200);
    }

    #[test]
    fn compiler_error_at_the_end_survives_capping() {
        let s = format!("{}\nerror[E0308]: mismatched types", "warnung\n".repeat(20_000));
        let out = cap_shell_output(s);
        assert!(out.ends_with("error[E0308]: mismatched types"));
    }
}
