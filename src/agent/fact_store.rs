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
