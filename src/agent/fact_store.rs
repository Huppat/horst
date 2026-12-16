//! Fakten-Speicher für die Kontext-Kompaktierung.
//!
//! Ergänzt die bestehende Prosa-Zusammenfassung (`Conversation.summary`) um einen
//! robusteren, strukturierten Speicher für stabile Einzelfakten (Dateien,
//! Entscheidungen, Fehler-Fixes, offene Aufgaben) und das übergeordnete
//! Projektziel — beides überlebt mehrere Kompaktierungs-Runden ohne das
//! schleichende Verwaschen einer wiederholt zusammengefassten Zusammenfassung.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fact {
    /// z.B. "Datei", "Entscheidung", "Fehler-Fix", "Offene Aufgabe" — freier Text,
    /// keine geschlossene Aufzählung (die KI wählt selbst eine passende Kategorie).
    pub category: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FactStore {
    /// Übergeordnetes Projekt-/Programmziel — eigenes, geschütztes Feld, kein
    /// Fakt unter vielen. Wird nur überschrieben, wenn die KI beim
    /// Fakten-Abgleich eine eindeutige, explizite Zielformulierung erkennt.
    #[serde(default)]
    pub goal: Option<String>,
    /// Von `assess_task()` einmalig zu Aufgabenbeginn festgelegt: welche Art
    /// von Information für DIESE Aufgabe wichtig ist. Referenz für den
    /// laufenden Scanner (`scan_for_facts`) — ohne diese Liste hätte der
    /// Scanner nichts, wogegen er neue Funde einordnen könnte.
    #[serde(default)]
    pub watch_categories: Vec<String>,
    #[serde(default)]
    pub facts: Vec<Fact>,
    /// Einmal-Marker: wird beim manuellen Abbruch eines Tasks gesetzt (siehe
    /// `ElectronMsg::Cancel` in `ipc.rs`). Die NÄCHSTE Nutzernachricht danach
    /// bekommt dadurch eine besondere Behandlung (siehe `Runner::new`) — live
    /// beobachtet (SVP-Beispiel, 2026-07-13): eine Nachricht direkt nach einem
    /// Abbruch trägt oft eine wichtige Statusmeldung ("jetzt funktioniert
    /// es"), die weder als reine Fortsetzung noch als komplett neue Aufgabe
    /// zuverlässig über die üblichen billigen Klassifikatoren zu erkennen ist.
    #[serde(default)]
    pub was_cancelled: bool,
}

/// Kategorie für die komprimierte Übernahme des Denktexts (siehe
/// `FactStore::add_decision_facts`): pro Modell-Runde EIN Satz, mechanisch aus dem
/// Rohtext geschnitten — nie der Rohtext selbst.
pub const DECISION_CATEGORY: &str = "Entscheidung";

/// Wie viele Entscheidungs-Sätze insgesamt überleben (die ältesten fallen raus) und wie
/// viele ein einzelner Task höchstens beisteuert. Begrenzt, weil diese Sätze bei jedem
/// Task-Start im System-Prompt landen — ein unbegrenzter Denk-Echo würde dort nach
/// kurzer Zeit mehr Platz brauchen als die eigentlichen Fakten.
const MAX_DECISION_FACTS: usize = 12;
const MAX_DECISION_FACTS_PER_TASK: usize = 6;

/// Kappen für die vom Scanner gesammelten Fakten. Gemessen am 16.12.2026 in der Aufgabe
/// pagoda/test: 445 Fakten über 76.057 Zeichen, davon 142 in nur einer Kategorie — und
/// alle standen in JEDER Anfrage (Prompt: 163.000 Tokens). Die Fakten sind Gedächtnis,
/// nicht der Arbeitsstoff; sie dürfen den Arbeitsstoff nicht verdrängen.
const MAX_FAKTEN: usize = 120;
const MAX_FAKTEN_PRO_KATEGORIE: usize = 25;

fn facts_path(workspace: &Path) -> PathBuf {
    workspace.join("sessions").join("facts.json")
}

/// Grober Überlappungs-Test, ob zwei Entscheidungs-Sätze dasselbe meinen (einer steckt
/// wortwörtlich im anderen). Bewusst keine Semantik-Maschinerie: Doppelt gemerkte
/// Denk-Sätze wären im System-Prompt reine Platzverschwendung.
fn decision_overlaps(a: &str, b: &str) -> bool {
    let a = a.to_lowercase();
    let b = b.to_lowercase();
    a.contains(&b) || b.contains(&a)
}

impl FactStore {
    pub fn load(workspace: &Path) -> Self {
        std::fs::read_to_string(facts_path(workspace))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, workspace: &Path) -> anyhow::Result<()> {
        let path = facts_path(workspace);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// Neue Aufgabe erkannt: verwirft alte Fakten/Kategorien einer vorigen,
    /// evtl. nie abgeschlossenen Aufgabe (z.B. nach einem Give-up) und startet
    /// mit nur dem neuen Ziel — Fakten gehören zu GENAU EINER Aufgabe, nicht
    /// zur ganzen Sitzung.
    pub fn reset_for_task(goal: String) -> Self {
        Self {
            goal: Some(goal),
            watch_categories: Vec::new(),
            facts: Vec::new(),
            was_cancelled: false,
        }
    }

    /// Aufgabe komplett abgeschlossen — die Fakten dieser Aufgabe werden nicht
    /// mehr gebraucht.
    pub fn clear() -> Self {
        Self::default()
    }

    /// Denk-Sätze eines Tasks übernehmen (siehe `DECISION_CATEGORY`): die neuesten
    /// `MAX_DECISION_FACTS_PER_TASK` Sätze, Überlappendes wird übersprungen, und die
    /// ältesten Entscheidungs-Sätze fliegen raus, wenn das Limit voll ist. Gibt zurück,
    /// ob etwas Neues dazugekommen ist (dann lohnt sich das Speichern).
    ///
    /// Läuft beim Task-ENDE, bevor `clear()` die Fakten dieser Aufgabe verwirft — die
    /// Denk-Sätze sind genau das, was eine nächste Aufgabe über diese Entscheidungslage
    /// wissen soll, ohne den Rohtext zu sehen.
    pub fn add_decision_facts(&mut self, sentences: &[String]) -> bool {
        // Neueste Sätze zuerst durchgehen, aber in chronologicaler Reihenfolge anhängen.
        let recent: Vec<&String> = sentences
            .iter()
            .rev()
            .take(MAX_DECISION_FACTS_PER_TASK)
            .rev()
            .collect();

        let mut added = false;
        for sentence in recent {
            let trimmed = sentence.trim();
            if trimmed.is_empty() {
                continue;
            }
            let known = self
                .facts
                .iter()
                .any(|f| f.category == DECISION_CATEGORY && decision_overlaps(&f.text, trimmed));
            if known {
                continue;
            }
            self.facts.push(Fact {
                category: DECISION_CATEGORY.to_string(),
                text: trimmed.to_string(),
            });
            added = true;
        }

        if added {
            let positions: Vec<usize> = self
                .facts
                .iter()
                .enumerate()
                .filter(|(_, f)| f.category == DECISION_CATEGORY)
                .map(|(index, _)| index)
                .collect();
            if positions.len() > MAX_DECISION_FACTS {
                // Absteigend entfernen, damit die vorherigen Indizes gültig bleiben.
                let drop = positions.len() - MAX_DECISION_FACTS;
                for index in positions.into_iter().take(drop).rev() {
                    self.facts.remove(index);
                }
            }
        }

        added
    }

    /// Neue Funde des laufenden Scanners übernehmen — ohne Doppelungen, mit Kappen.
    /// Entscheidungs-Sätze übernimmt der Scanner nicht: die kommen ausschließlich über
    /// `add_decision_facts`, mechanisch komprimiert und ohnehin begrenzt. Gibt zurück,
    /// wie viele Fakten tatsächlich dazugekommen sind.
    pub fn fuege_fakten_hinzu(&mut self, neue: Vec<Fact>) -> usize {
        let mut aufgenommen = 0;
        for fakt in neue {
            let text = fakt.text.trim();
            if text.is_empty() || fakt.category == DECISION_CATEGORY {
                continue;
            }
            let bekannt = self
                .facts
                .iter()
                .any(|bestehend| bestehend.text.trim().eq_ignore_ascii_case(text));
            if bekannt {
                continue;
            }
            self.facts.push(Fact {
                category: fakt.category.clone(),
                text: text.to_string(),
            });
            aufgenommen += 1;
        }
        if aufgenommen > 0 {
            self.kappe_fakten();
        }
        aufgenommen
    }

    /// Setzt beide Kappen durch: höchstens `MAX_FAKTEN_PRO_KATEGORIE` Einträge pro
    /// Kategorie und `MAX_FAKTEN` insgesamt. Entfernt werden die ÄLTESTEN — die neuen
    /// beschreiben den Stand, auf dem die nächste Runde aufbaut. Entscheidungs-Sätze
    /// bleiben verschont, solange es noch etwas anderes zu entfernen gibt.
    pub fn kappe_fakten(&mut self) {
        let kategorien: Vec<String> = {
            let mut gesehen: Vec<String> = Vec::new();
            for fakt in &self.facts {
                if !gesehen.iter().any(|k| k == &fakt.category) {
                    gesehen.push(fakt.category.clone());
                }
            }
            gesehen
        };
        for kategorie in kategorien {
            loop {
                let voll: Vec<usize> = self
                    .facts
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.category == kategorie)
                    .map(|(index, _)| index)
                    .collect();
                if voll.len() <= MAX_FAKTEN_PRO_KATEGORIE {
                    break;
                }
                self.facts.remove(voll[0]);
            }
        }

        while self.facts.len() > MAX_FAKTEN {
            let zeiger = self
                .facts
                .iter()
                .position(|f| f.category != DECISION_CATEGORY)
                .unwrap_or(0);
            self.facts.remove(zeiger);
        }
    }

    /// Markiert, dass der Nutzer den laufenden Task manuell abgebrochen hat —
    /// die nächste Nachricht danach bekommt dadurch eine Sonderbehandlung
    /// (siehe `Runner::new`). Lädt/speichert selbst, damit `ipc.rs` nicht mit
    /// dem `FactStore`-Innenleben hantieren muss.
    pub fn mark_cancelled(workspace: &Path) {
        let mut store = Self::load(workspace);
        store.was_cancelled = true;
        let _ = store.save(workspace);
    }
}

/// Regelbasierter Scanner: findet Kandidaten-Textstellen in den zu faltenden
/// Turns, OHNE sie zu bewerten — die Einordnung "wichtig oder nicht" übernimmt
/// der KI-Aufruf in `Runner::dedupe_and_merge_facts`. Bewusst ohne Regex-Crate,
/// analog zum handgeschriebenen Tokenizing in `safety.rs`.
pub fn extract_candidates(turns: &[crate::api::types::WireMessage]) -> Vec<String> {
    const FILE_EXTENSIONS: &[&str] = &[
        ".rs", ".sh", ".toml", ".json", ".md", ".py", ".js", ".yml", ".yaml",
    ];
    const ERROR_MARKERS: &[&str] = &["FEHLER:", "ERROR:", "Error:", "Exit-Code", "Xid"];

    let mut out = Vec::new();
    for turn in turns {
        let Some(content) = turn.content.as_deref() else {
            continue;
        };

        // Backtick-Spans (Dateinamen, Befehle, Versionsnummern werden oft so erwähnt).
        let mut in_span = false;
        let mut current = String::new();
        for ch in content.chars() {
            if ch == '`' {
                if in_span && !current.trim().is_empty() {
                    out.push(current.trim().to_string());
                }
                current.clear();
                in_span = !in_span;
                continue;
            }
            if in_span {
                current.push(ch);
            }
        }

        // Wortweise: Dateiendungen, Versionsnummern (X.Y.Z), Fehler-Marker.
        for word in content.split_whitespace() {
            let trimmed = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '/' && c != '_' && c != '-');
            if trimmed.is_empty() {
                continue;
            }
            if FILE_EXTENSIONS.iter().any(|ext| trimmed.ends_with(ext)) {
                out.push(trimmed.to_string());
                continue;
            }
            if is_version_like(trimmed) {
                out.push(trimmed.to_string());
                continue;
            }
        }

        for marker in ERROR_MARKERS {
            if let Some(pos) = content.find(marker) {
                let snippet: String = content[pos..].chars().take(120).collect();
                out.push(snippet.trim().to_string());
            }
        }
    }

    out.sort();
    out.dedup();
    out
}

/// Grobe Heuristik für "X.Y.Z"-artige Versionsnummern (mind. zwei Punkte,
/// jedes Segment nur Ziffern).
fn is_version_like(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}
