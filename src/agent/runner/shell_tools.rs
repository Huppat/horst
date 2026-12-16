//! Shell-Werkzeug: Befehle ausführen. Variante B (kein Approval außer bei wichtigen
//! Befehlen), harte Sicherheitssperren, sudo per gemerktem Passwort über stdin.

use serde_json::Value;
use std::sync::Arc;
use tracing::info;

use super::Runner;
use crate::flux_lauf;
use crate::safety;
use crate::shell::manager::ShellManager;

/// Standard-Timeout für einen Vordergrund-Shell-Befehl, falls die KI keinen
/// eigenen Wert angibt. Obergrenze verhindert, dass ein einzelner Befehl den
/// Task endlos blockiert (z.B. bei versehentlicher Dauerschleife).
const DEFAULT_SHELL_TIMEOUT_SECS: u64 = 60;
const MAX_SHELL_TIMEOUT_SECS: u64 = 1200;

/// Untergrenze für einen Umschalter-Lauf mit EINEM Bild. Der Lauf muss bis zu seiner eigenen
/// Fertigmeldung durchkommen, sonst bricht das Werkzeug ihn ab und antwortet mit „Zeitlimit
/// überschritten — … im Hintergrund starten" — genau der Weg zurück in den Fehler, den die
/// Zurückweisung unten sperrt. Gemessen am 9.11.2026: ein Lauf 2048×2048 mit 20 Steps 130 s
/// (15:20:46 → 15:22:50), davon 24 s Server-Neustart. Die eigene Stillstandsuhr des Skripts
/// (300 s ohne neue Logzeile) begrenzt einen echten Hänger von selbst, diese Zahl muss also
/// nur das längste legitime Bild durchlassen.
const FLUX_UMSCHALTER_MIN_TIMEOUT_SECS: u64 = 600;

/// Grundlast eines Umschalter-Laufs: Text-Server stoppen, GPU frei bekommen, Text-Server zurück.
/// Gemessen am 9.11.2026 über sechs Läufe: 34-38 s für das Stoppen, ~40 s bis das Modell wieder
/// gemeldet wird. Die Zahl sitzt darüber, weil der Umschalter inzwischen mehrere Durchgänge
/// hintereinander rechnet und jeder Übergang dazwischen dasselbe Aufräumen kostet.
const FLUX_UMSCHALTER_GRUND_SEKUNDEN: u64 = 150;

/// Ansatz pro bestelltem Bild. Gemessen am 9.11.2026 auf dieser Maschine (RTX 4070 SUPER,
/// 12 GiB, 2048×2048, 20 Steps): FLUX.2 klein 150-152 s je Bild (6,2-6,3 s/Step), FLUX.3 klein
/// 88-92 s je Bild (3,7-3,8 s/Step); der Textencoder läuft je Durchgang einmal (14 s bzw. 5 s).
/// Der Ansatz liegt über dem teuersten gemessenen Bild — ein Lauf soll durchkommen, bevor das
/// Werkzeug ihn abbricht. Zu knapp ist hier die kleinere Gefahr: das Skript meldet sich selbst,
/// wenn es nicht weiterkommt.
const FLUX_UMSCHALTER_PRO_BILD_SEKUNDEN: u64 = 200;

/// Die Zeit, die ein Umschalter-Befehl wirklich braucht: so viele Durchgänge, wie
/// `--prompt-file` nennt, je so viele Bilder, wie `-b` bestellt. Ohne diese Rechnung hinge
/// ein Sechs-Prompt-Lauf (sechs sd-cli-Durchgänge, ein Umschalt-Vorgang) an einer Grenze,
/// die für ein einziges Bild gedacht war.
fn flux_umschalter_untergrenze(command: &str) -> u64 {
    let durchgaenge = flux_lauf::durchgaenge_im_befehl(command);
    let bilder = flux_lauf::bilder_im_befehl(command);
    let bilder_gesamt = durchgaenge.saturating_mul(bilder);
    FLUX_UMSCHALTER_MIN_TIMEOUT_SECS.max(
        FLUX_UMSCHALTER_GRUND_SEKUNDEN
            .saturating_add(FLUX_UMSCHALTER_PRO_BILD_SEKUNDEN.saturating_mul(bilder_gesamt)),
    )
}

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

/// Erkennt Binärdatenmüll in Shell-Ausgaben (z.B. `cat` auf eine .debug-/ELF-Datei).
/// `read_file` verweigert Binärdateien strikt (siehe fs/read.rs), aber `run_shell` bekam
/// die Ausgabe bislang immer per `from_utf8_lossy` durchgereicht — reiner Datenmüll landete
/// dann unverändert im Chat, sprengte den Kontext und ließ das Modell danach hängen (live
/// beobachtet 2026-07-05: `.shstrtab`/`.dynsym`-Reste einer .debug-Datei im Chat-Fenster).
/// Ersatzzeichen (kommen nur bei ungültigem UTF-8 vor) oder NUL-Bytes sind das verlässlichste
/// Signal — echter Text erzeugt beides praktisch nie.
fn looks_binary(s: &str) -> bool {
    if s.contains('\0') {
        return true;
    }
    let replacement_chars = s.matches('\u{FFFD}').count();
    replacement_chars > 20
}

/// Werkzeuge, deren Exit-Code 1 "nichts gefunden" heißt — ein Ergebnis, kein Fehler.
const NO_MATCH_TOOLS: &[&str] = &[
    "grep", "egrep", "fgrep", "zgrep", "rg", "ag", "pgrep", "pidof", "test", "[",
];

/// Werkzeuge, deren Exit-Code 1 "es gibt Unterschiede" heißt — ebenfalls ein Ergebnis.
const DIFF_TOOLS: &[&str] = &["diff", "cmp", "colordiff"];

/// Den Befehlsnamen ermitteln, dessen Exit-Code am Ende zählt: das letzte Kommando
/// der Zeile — nach Pipes ebenso wie nach `&&`, `||`, `;` oder Zeilenumbruch.
fn exit_code_owner(command: &str) -> String {
    let mut start = 0;
    for (i, c) in command.char_indices() {
        if matches!(c, '|' | '&' | ';' | '\n') {
            start = i + c.len_utf8();
        }
    }
    command[start..]
        .split_whitespace()
        // Vorangestelltes sudo, dessen Optionen und Variablenzuweisungen überspringen.
        .find(|w| *w != "sudo" && !w.starts_with('-') && !w.contains('='))
        .map(|w| w.rsplit('/').next().unwrap_or(w).trim_matches('"').to_string())
        .unwrap_or_default()
}

/// Übersetzt das Ende eines Shell-Befehls in eine Meldung, die das Modell verwerten kann.
/// Ergebnisse, die nur technisch einen Exit-Code ≠ 0 tragen (kein Suchtreffer, gefundene
/// Unterschiede, vorzeitig geschlossene Pipe), werden NICHT als Fehler ausgegeben — sonst
/// hält das Modell einen erfolgreich beantworteten Befehl für fehlgeschlagen.
fn format_shell_exit(command: &str, code: i32, stdout: &str, stderr: &str) -> String {
    let tool = exit_code_owner(command);
    let combined = match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout.to_string(),
        (true, false) => stderr.to_string(),
        (false, false) => format!("{stdout}\n{stderr}"),
    };

    if code == 1 && stderr.trim().is_empty() {
        if NO_MATCH_TOOLS.contains(&tool.as_str()) {
            return format!(
                "Kein Treffer: '{tool}' hat nichts gefunden. Der Befehl selbst lief fehlerfrei."
            );
        }
        if DIFF_TOOLS.contains(&tool.as_str()) {
            return cap_shell_output(format!("Unterschiede gefunden:\n{combined}"));
        }
    }

    // 141 = SIGPIPE: ein nachgeschaltetes 'head' o.ä. hat die Pipe geschlossen.
    if code == 141 {
        return cap_shell_output(if combined.trim().is_empty() {
            "Befehl abgeschlossen (Ausgabe vorzeitig beendet).".to_string()
        } else {
            combined
        });
    }

    let meaning = match code {
        2 => "falsche Verwendung oder ungültige Option",
        124 => "Zeitlimit überschritten — der Befehl lief länger als erlaubt. Mit \
               'erwartete_dauer_sekunden' mehr Zeit geben oder im Hintergrund starten",
        126 => "nicht ausführbar — fehlendes Ausführungsrecht oder abgebrochene Rechteabfrage",
        127 => "Befehl nicht gefunden — Name falsch geschrieben oder Programm nicht installiert",
        130 => "abgebrochen (Strg+C)",
        137 => "abgeschossen (SIGKILL) — häufig zu wenig Arbeitsspeicher",
        139 => "abgestürzt (Speicherzugriffsfehler)",
        _ => "",
    };
    let headline = if meaning.is_empty() {
        format!("FEHLER: Befehl fehlgeschlagen (Exit-Code {code}).")
    } else {
        format!("FEHLER: {meaning} (Exit-Code {code}).")
    };

    let mut detail = String::new();
    if !stdout.trim().is_empty() {
        detail.push_str(&format!("\nStandard-Ausgabe:\n{}", cap_shell_output(stdout.to_string())));
    }
    if !stderr.trim().is_empty() {
        detail.push_str(&format!("\nFehler-Ausgabe:\n{}", cap_shell_output(stderr.to_string())));
    }
    if detail.is_empty() {
        detail.push_str("\nKeine Ausgabe — ohne -q/-s bzw. /dev/null wiederholen.");
    }
    cap_shell_output(format!("{headline}{detail}"))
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
        // KI kann für absehbar lange Befehle (Kompilieren, große Downloads) einen
        // höheren Wert angeben, statt dass der Runner das aus dem Befehlstext errät.
        let timeout_secs = args["erwartete_dauer_sekunden"]
            .as_u64()
            .map(|v| v.clamp(1, MAX_SHELL_TIMEOUT_SECS))
            .unwrap_or(DEFAULT_SHELL_TIMEOUT_SECS);
        // Ein Umschalter-Lauf läuft immer blockierend bis zu seiner Fertigmeldung — seine
        // Zeit darf nicht am Wert des Modells hängen (9.11.2026: für eine Kette dreier Läufe
        // standen 60 s da). Die Untergrenze richtet sich nach dem, was der Befehl bestellt:
        // Durchgänge × Bilder je Durchgang. Sie liegt bewusst über MAX_SHELL_TIMEOUT_SECS
        // hinaus — die Obergrenze gehört den Befehlen, die das Modell selbst verlängert; ein
        // Umschalter-Lauf, der sechs Bilder rechnet, braucht sechs Bilder Zeit.
        let timeout_secs = if flux_lauf::befehl_betrifft_flux_umschalter(&command) {
            timeout_secs.max(flux_umschalter_untergrenze(&command))
        } else {
            timeout_secs
        };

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
        if safety::is_forbidden_root_scan(&command) {
            return "FEHLER: Uneingeschränkte Suche über das gesamte Dateisystem ('/') ist \
                gesperrt — sie läuft über alle eingehängten Laufwerke hinweg und kann das \
                System für längere Zeit komplett einfrieren. Stattdessen zuerst die \
                Ordner in '/' auflisten (list_dir oder 'ls /') und dann gezielt einzelne \
                Unterordner nacheinander durchsuchen (z.B. erst 'find /home -iname ...', \
                danach 'find /opt -iname ...' usw.), damit das System zwischendurch \
                immer wieder frei wird."
                .to_string();
        }

        // Ein Browser ohne Grafikkarte rendert die Seite auf der CPU und bläst dabei den
        // einzelnen Prozess auf Gigabytes auf. Live am 16.12.2026: headless Brave mit
        // `--use-angle=swiftshader` auf einer Three.js-Voxel-Seite lief bis 4 GB JS-Heap —
        // das Werkzeug-Ergebnis enthielt den V8-Kollaps („Mark-Compact 4018.7 (4040.0) MB …
        // last resort", GC-Pausen von neun Sekunden) — und drei solcher Instanzen waren
        // parallel unterwegs. Bei dauerhaft vollem Arbeitsspeicher (Engine) brachte das den
        // ganzen Desktop an die Kante.
        if safety::befehl_startet_browser(&command) && safety::browser_mit_softwarerendern(&command) {
            return "FEHLER: Browser-start immer MIT Grafikkarte — kein `--use-angle=swiftshader`, \
                kein `--use-gl=cpu`, kein `--disable-gpu` bei Grafikseiten. Software-Rendering \
                holt sich Gigabytes Arbeitsspeicher und legt den Desktop lahm. Für Seiten ohne \
                eigenen Browser-Aufruf die eingebaute Browser-Sitzung benutzen \
                (web_search / lies_webseite); wenn schon ein Browser läuft, erst diesen \
                weiterverwenden oder schließen."
                .to_string();
        }
        if safety::befehl_startet_browser(&command) && safety::browser_test_instanz_laeuft_bereits() {
            return "FEHLER: Es läuft schon ein Test-Browser (headless oder Wegwerf-Profil unter \
                /tmp). Nie zwei Browser nebeneinander: erst prüfen, ob die laufende Instanz noch \
                gebraucht wird. Wenn ja — mit ihr weiterarbeiten. Wenn nein — sie schließen \
                (Fenster schließen oder `pkill -f` mit einem eindeutigen Teil des Startbefehls) \
                und dann eine neue starten."
                .to_string();
        }

        // Der FLUX-Umschalter wird nie abgetrennt. Er stoppt denselben Text-Server, über den
        // Horst denkt: ein abgetrennter Lauf heißt, dass die nächste Modell-Anfrage an einen
        // Server geht, der gerade absichtlich nicht antwortet. Live am 9.11.2026, 15:22:50 —
        // drei Läufe in einem `nohup … &`, Horsts Anfrage traf den Server eine Sekunde, bevor
        // der zweite Lauf ihn abschoss; der Server meldete die Anfrage als fertig mit null
        // generierten Token, und der Task endete mit der Leere-Meldung, obwohl die Bilder
        // längst durchgerechnet waren. Richtiger Ablauf: ein blockierender Aufruf pro Bild,
        // dazwischen eine Denk-Runde — das Skript kehrt erst zurück, wenn der Text-Server
        // wieder läuft und `=== fertig ===` im Log steht.
        if flux_lauf::befehl_betrifft_flux_umschalter(&command)
            && crate::shell::manager::has_background_ampersand(&command)
        {
            return "FEHLER: Ein FLUX-Lauf wird nicht in den Hintergrund gestellt. Der \
                Umschalter hält den Text-Server an, während er rechnet — in dieser Zeit ist \
                auch Horst nicht erreichbar, und die nächste Anfrage ginge an einen Server, \
                der gerade absichtlich nicht antwortet. Jeder Lauf bleibt blockierend, bis \
                das Skript den Server wieder hochgefahren und '=== fertig ===' gemeldet hat: \
                ein Aufruf, eine Denk-Runde, der nächste Aufruf mit dem nächsten Prompt. Kein \
                '&' und kein 'nohup' daran."
                .to_string();
        }

        // Variante B: direkt ausführen — Nachfrage nur bei wichtigen Befehlen
        // (Software installieren/entfernen, Datenträger-Eingriffe).
        if safety::command_needs_confirmation(&command) {
            match self.request_approval(command.clone(), reason).await {
                Ok(true) => {}
                Ok(false) => return "FEHLER: Nutzer hat den Befehl abgelehnt.".to_string(),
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
            return "FEHLER: '&' zusammen mit sudo wird nicht unterstützt. Ohne '&' im \
                Vordergrund ausführen — oder ohne sudo, wenn Hintergrund nötig."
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
        let skip = Arc::new(std::sync::atomic::AtomicBool::new(false));

        match shell.run_command_interruptible(&command, Some(&self.workspace), skip, self.task_abort.clone(), timeout_secs) {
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
                } else if looks_binary(&result) {
                    result = "FEHLER: Ausgabe enthält Binärdaten — nicht angezeigt. Dateityp \
                        mit 'file <pfad>' bestimmen."
                        .to_string();
                }
                // Exit-Code ≠ 0 auswerten: echte Fehler klar kennzeichnen, stdout und
                // stderr getrennt zeigen (live beobachtet: stderr wurde als "Erfolg"
                // interpretiert) — Nicht-Fehler wie "kein Treffer" bleiben unmarkiert.
                if output.status != 0 {
                    return format_shell_exit(&command, output.status, &output.stdout, &output.stderr);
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
        } else if looks_binary(&result) {
            result = "FEHLER: Die Ausgabe enthält Binärdaten und wird nicht angezeigt \
                (z.B. eine kompilierte Datei oder ein .debug-Symbol-Archiv). Nutze \
                stattdessen 'file <pfad>' um den Dateityp zu bestimmen."
                .to_string();
        }
        if code != 0 {
            return format_shell_exit(command, code, &stdout, &stderr);
        }
        cap_shell_output(result)
    }
}
