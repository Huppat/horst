/// Langzeit-Gedächtnis für Horst.
///
/// Speichert Fakten (Titel + Inhalt) dauerhaft in ~/.config/horst/memory.json.
/// Abruf-Modell „Hybrid": die Titel (Stichwort-Index) liegen im System-Prompt,
/// den Volltext holt Horst bei Bedarf über das Tool `erinnere_dich`.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tracing::info;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub title: String,
    pub content: String,
    pub created: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Memory {
    #[serde(default)]
    pub entries: Vec<MemoryEntry>,
}

impl Memory {
    pub fn load() -> Self {
        match std::fs::read_to_string(memory_path()) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
            Err(_) => Memory::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = memory_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(self)?)?;
        info!("Gedächtnis gespeichert ({} Einträge)", self.entries.len());
        Ok(())
    }

    /// Fügt einen Eintrag hinzu oder ersetzt einen vorhandenen mit gleichem Titel.
    pub fn add(&mut self, title: &str, content: &str) {
        let title = title.trim().to_string();
        let content = content.trim().to_string();
        let created = chrono::Local::now().format("%Y-%m-%d").to_string();

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.title.eq_ignore_ascii_case(&title))
        {
            existing.content = content;
            existing.created = created;
        } else {
            self.entries.push(MemoryEntry { title, content, created });
        }
    }

    /// Titel-Liste für den Stichwort-Index im System-Prompt (bei sehr vielen gekappt).
    pub fn titles(&self) -> Vec<String> {
        const MAX_INDEX: usize = 60;
        self.entries
            .iter()
            .rev() // neueste zuerst
            .take(MAX_INDEX)
            .map(|e| e.title.clone())
            .collect()
    }

    /// Findet Einträge, die zur Anfrage passen (Substring auf Titel/Inhalt oder
    /// ein Wort der Anfrage im Titel). Case-insensitive.
    pub fn recall(&self, query: &str) -> Vec<MemoryEntry> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let words: Vec<&str> = q.split_whitespace().collect();
        self.entries
            .iter()
            .filter(|e| {
                let title = e.title.to_lowercase();
                let content = e.content.to_lowercase();
                title.contains(&q)
                    || content.contains(&q)
                    || words.iter().any(|w| title.contains(w))
            })
            .cloned()
            .collect()
    }

}

fn memory_path() -> PathBuf {
    crate::config::data_dir().join("memory.json")
}

#[cfg(test)]
mod tests {
    use super::Memory;

    #[test]
    fn add_and_recall() {
        let mut m = Memory::default();
        m.add("Linux-Distribution", "Der Nutzer nutzt Linux Mint mit Cinnamon.");
        m.add("Antwortstil", "Mag knappe, direkte Antworten.");

        let hits = m.recall("Linux Mint");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Linux-Distribution");

        // Wort-Treffer im Titel
        assert_eq!(m.recall("antwortstil").len(), 1);
    }

    #[test]
    fn add_replaces_same_title() {
        let mut m = Memory::default();
        m.add("Drucker", "HP LaserJet");
        m.add("drucker", "Brother Tintenstrahl"); // gleicher Titel (case-insensitive)
        assert_eq!(m.entries.len(), 1);
        assert_eq!(m.entries[0].content, "Brother Tintenstrahl");
    }

    #[test]
    fn titles_newest_first() {
        let mut m = Memory::default();
        m.add("A", "1");
        m.add("B", "2");
        let titles = m.titles();
        assert_eq!(titles[0], "B");
    }

}
