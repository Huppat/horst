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
    #[serde(default)]
    pub facts: Vec<Fact>,
}

fn facts_path(workspace: &Path) -> PathBuf {
    workspace.join("sessions").join("facts.json")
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
