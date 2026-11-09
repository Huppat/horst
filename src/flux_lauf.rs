//! Erkennen, ob gerade ein FLUX-Umschalter-Lauf läuft.
//!
//! Der Umschalter (`~/.local/share/horsti/flux-umschalter*.sh`) stoppt für die Dauer eines
//! Bild-Laufs den Text-Server — und das ist derselbe Server, über den Horst denkt. Startet
//! das Modell den Umschalter im Hintergrund (Abtrennen wegen `&`), geht die nächste
//! Modell-Anfrage an einen toten Server und der Task endet mit „Interner Fehler", während
//! FLUX noch rechnet. Der Runner fragt deshalb vor jeder Modell-Anfrage hier: läuft so ein
//! Lauf noch?
//!
//! Als Anzeichen dienen ausschließlich die Logdateien, die das Skript selbst schreibt:
//!   `run-<STAMP>.log`    — Meldungen des Skripts, endet mit `=== fertig ===`
//!   `flux-<STAMP>.log`   — sd-cli-Fortschritt (wächst alle ~6 s)
//!   `strata-<STAMP>.log` — Ausgabe des wieder anlaufenden Text-Servers
//!
//! Die Fertigmeldung steht auf jedem Weg im Log, der nach dem Argument-Check erreicht wird —
//! frühe Abbrüche vorher legen gar kein Log an. Ein Log ohne Fertigmeldung heißt also:
//! dieser Lauf lebt noch, oder er wurde von außen abgeschossen.
//!
//! Auf die Stillstandsuhr des Skripts (`STILLSTAND_SEKUNDEN` in der Vorlage) ist Horst nicht
//! angewiesen: schlägt sie an, beendet das Skript sd-cli, startet den Text-Server neu und
//! schreibt damit selbst seine Fertigmeldung. „Warten bis `=== fertig ===`" ist dadurch von
//! selbst begrenzt — eine zweite Uhr in Horst wäre nur eine zweite Chance, zu früh aufzugeben.

use std::fs;
use std::path::{Path, PathBuf};

/// Derselbe Ordner, den das Umschalter-Skript anlegt (`RUN_DIR`).
const RUN_DIR: &str = "/tmp/flux-umschalter";
/// Lauf-Logs heißen `run-<STAMP>.log`, der STAMP ist `JJJJMMTT-HHMMSS`.
const RUN_PREFIX: &str = "run-";
/// Letzte Zeile jedes vollständig durchlaufenen Laufs.
const DONE_MARKER: &str = "=== fertig ===";
/// Ankündigung im Lauf-Log: `erwartete Dauer ~169s`.
const ERWARTET_TEXT: &str = "erwartete Dauer ~";
/// Kennzeichen aller Umschalter-Fassungen — `flux-umschalter.sh`, `flux-umschalter-ref.sh`,
/// `flux-umschalter-flux2.sh`, `flux-umschalter-flux2-ref.sh`. Auch die Variable, in der das
/// Modell den Pfad zwischenparkt (`S=~/.local/share/horsti/flux-umschalter.sh`), enthält ihn.
const UMSCHALTER_KENNZEICHEN: &str = "flux-umschalter";

/// Betrifft dieser Befehl den FLUX-Umschalter? Bewusst eine reine Namensprüfung: wer den
/// Umschalter im Befehl stehen hat, hat die Bild-Erzeugung im Sinn. Ein solcher Befehl darf
/// nicht abgetrennt werden — der Umschalter stoppt denselben Text-Server, über den Horst
/// denkt (siehe die Zurückweisung in `shell_tools::execute_shell`).
pub fn befehl_betrifft_flux_umschalter(command: &str) -> bool {
    command.contains(UMSCHALTER_KENNZEICHEN)
}

/// Wie viele sd-cli-Durchgänge ein Umschalter-Befehl auslöst. `--prompt-file` darf wiederholt
/// werden und jeder Aufruf ist ein eigener Durchgang (eine Datei, ein Prompt, ein sd-cli);
/// ohne diese Option rechnet der Umschalter genau einen.
pub fn durchgaenge_im_befehl(command: &str) -> u64 {
    let genannt = command
        .split_whitespace()
        .filter(|t| *t == "--prompt-file")
        .count() as u64;
    genannt.max(1)
}

/// Wie viele Bilder ein Durchgang bestellt: `-b` / `--batch-count`, Standard 1 (der Umschalter
/// nimmt Zahlen über 6 ab, aber für die Zeitplanung zählt hier nur das Bestellte).
pub fn bilder_im_befehl(command: &str) -> u64 {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    for (i, t) in tokens.iter().copied().enumerate() {
        let wert: Option<&str> = if t == "-b" || t == "--batch-count" {
            tokens.get(i + 1).copied()
        } else {
            t.strip_prefix("--batch-count=").or_else(|| t.strip_prefix("-b="))
        };
        if let Some(v) = wert {
            if let Ok(n) = v.trim_matches(|c| c == '"' || c == '\'').parse::<u64>() {
                return n.max(1);
            }
        }
    }
    1
}

/// Der jüngste erkennbare Umschalter-Lauf.
#[derive(Debug, Clone)]
pub struct Lauf {
    /// Zeitstempel des Laufs, so wie er in den Logdateinamen steht.
    pub stamp: String,
    /// `erwartete Dauer ~169s` aus dem Log — eine Ansage für den Nutzer, kein Budget.
    pub erwartet_sekunden: Option<u64>,
}

impl Lauf {
    /// Steht die Fertigmeldung inzwischen im Log? Wird nach jedem Warteschritt neu gelesen,
    /// weil das Skript sie erst am Ende seines letzten Schrittes schreibt.
    pub fn ist_fertig(&self) -> bool {
        self.run_log_text()
            .map(|text| text.contains(DONE_MARKER))
            .unwrap_or(true)
    }

    /// Die letzte Meldung des Skripts in ihrem eigenen Wortlaut — die Oberfläche sagt damit,
    /// WAS der Lauf gerade tut (`FLUX meldet "2/3 images saved" nach 214s`), statt nur zu
    /// schweigen.
    pub fn letzte_meldung(&self) -> Option<String> {
        self.run_log_text().and_then(|text| {
            text.lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .map(|line| line.trim().to_string())
        })
    }

    /// Die berechnete Dauer als Ansage-Text, leer, wenn das Log sie nicht nennt.
    pub fn erwartete_ansage(&self) -> String {
        match self.erwartet_sekunden {
            Some(sekunden) => format!("~{sekunden} s"),
            None => String::new(),
        }
    }

    fn run_log_pfad(&self) -> PathBuf {
        Path::new(RUN_DIR).join(format!("{RUN_PREFIX}{}.log", self.stamp))
    }

    fn run_log_text(&self) -> Option<String> {
        fs::read_to_string(self.run_log_pfad()).ok()
    }
}

/// Läuft gerade ein Umschalter-Lauf, dessen Fertigmeldung noch aussteht? `None` gibt es,
/// wenn gar kein Log da ist oder der jüngste Lauf fertig gemeldet hat.
pub fn lauf_laeuft() -> Option<Lauf> {
    let stamp = juengster_stamp()?;
    let pfad = Path::new(RUN_DIR).join(format!("{RUN_PREFIX}{stamp}.log"));
    let text = fs::read_to_string(&pfad).ok()?;
    if text.contains(DONE_MARKER) {
        return None;
    }
    Some(Lauf {
        stamp,
        erwartet_sekunden: erwartete_sekunden(&text),
    })
}

/// Die Log-Namen tragen ihren Zeitstempel direkt nach `run-` und sind damit der reine
/// Uhrzeit-Stempel — Sortieren nach Name ist Sortieren nach Zeit.
fn juengster_stamp() -> Option<String> {
    let eintraege = fs::read_dir(RUN_DIR).ok()?;
    let mut stamps: Vec<String> = Vec::new();
    for eintrag in eintraege.flatten() {
        let name = eintrag.file_name().to_string_lossy().to_string();
        // `flux-…` und `strata-…` sind die anderen Logs desselben Laufs und keine eigenen
        // Läufe — sie werden übersprungen, nicht als Ende der Suche gedeutet.
        let Some(rest) = name.strip_prefix(RUN_PREFIX).and_then(|r| r.strip_suffix(".log"))
        else {
            continue;
        };
        if !rest.is_empty() {
            stamps.push(rest.to_string());
        }
    }
    stamps.sort();
    stamps.pop()
}

/// Ziffern direkt nach `erwartete Dauer ~` lesen, ohne das ganze Log zu zerlegen.
fn erwartete_sekunden(text: &str) -> Option<u64> {
    let stelle = text.find(ERWARTET_TEXT)? + ERWARTET_TEXT.len();
    let ziffern: String = text[stelle..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    ziffern.parse::<u64>().ok()
}
