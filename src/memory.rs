/// Langzeit-Gedächtnis für Horst.
///
/// Speichert Fakten (Titel + Inhalt) dauerhaft in ~/.config/horst/memory.json.
/// Abruf-Modell „Hybrid": die Titel (Stichwort-Index) liegen im System-Prompt,
/// den Volltext holt Horst bei Bedarf über das Tool `erinnere_dich`.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
    /// Bedeutungsvektoren je Eintrag (Titel → Embedding). Liegen in einer EIGENEN
    /// Datei (memory_embeddings.json, kompakt), damit memory.json menschenlesbar
    /// bleibt — ein Embedding sind tausende Gleitkommazahlen.
    #[serde(skip)]
    embeddings: HashMap<String, Vec<f32>>,
}

impl Memory {
    pub fn load() -> Self {
        let mut m: Memory = match std::fs::read_to_string(memory_path()) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
            Err(_) => Memory::default(),
        };
        m.embeddings = std::fs::read_to_string(embeddings_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // Verwaiste Embeddings (Eintrag gelöscht/umbenannt) aussortieren.
        let titles: std::collections::HashSet<String> =
            m.entries.iter().map(|e| e.title.to_lowercase()).collect();
        m.embeddings.retain(|k, _| titles.contains(&k.to_lowercase()));
        m
    }

    pub fn save(&self) -> Result<()> {
        let path = memory_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(self)?)?;
        // Embeddings separat und kompakt (ohne pretty) — reine Maschinen-Datei.
        std::fs::write(embeddings_path(), serde_json::to_string(&self.embeddings)?)?;
        info!("Gedächtnis gespeichert ({} Einträge)", self.entries.len());
        Ok(())
    }

    /// Hinterlegt den Bedeutungsvektor eines Eintrags (nach merke_dir oder Backfill).
    pub fn set_embedding(&mut self, title: &str, vector: Vec<f32>) {
        self.embeddings.insert(title.trim().to_string(), vector);
    }

    /// Einträge, denen noch ein Embedding fehlt — als (Titel, Text-für-Embedding).
    /// Grundlage für das Nachrüsten älterer Einträge beim Sitzungsstart.
    pub fn missing_embeddings(&self) -> Vec<(String, String)> {
        self.entries
            .iter()
            .filter(|e| !self.embeddings.contains_key(&e.title))
            .map(|e| (e.title.clone(), embed_text(&e.title, &e.content)))
            .collect()
    }

    /// Semantischer Abruf: die `k` ähnlichsten Einträge zur Anfrage, sofern ihre
    /// Kosinus-Ähnlichkeit über `min_sim` liegt. Einträge ohne Embedding werden
    /// übersprungen (die fängt der Stichwort-Abruf auf).
    pub fn recall_semantic(&self, query: &[f32], k: usize, min_sim: f32) -> Vec<MemoryEntry> {
        let mut scored: Vec<(f32, &MemoryEntry)> = self
            .entries
            .iter()
            .filter_map(|e| {
                let emb = self.embeddings.get(&e.title)?;
                let sim = crate::api::embeddings::cosine(query, emb);
                (sim >= min_sim).then_some((sim, e))
            })
            .collect();
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        scored.into_iter().take(k).map(|(_, e)| e.clone()).collect()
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

    /// Automatischer Abruf für den Task-Start: findet Einträge, die zur aktuellen
    /// Nutzernachricht passen, ohne dass das Modell aktiv nachfragen muss.
    ///
    /// Bewusst konservativer als `recall` (das für das explizite Werkzeug
    /// `erinnere_dich` mit kurzen Suchbegriffen gedacht ist): eine ganze
    /// Nutzernachricht enthält viele Füllwörter, deshalb werden Stoppwörter und
    /// Kurzwörter gefiltert. Titel matchen ab 4 Zeichen Wortlänge, Inhalte erst ab 5
    /// (Inhalts-Treffer über kurze Fragmente wären zu rauschig). Maximal
    /// `MAX_AUTO_RECALL` Einträge, neueste zuerst.
    pub fn recall_for_task(&self, user_text: &str) -> Vec<MemoryEntry> {
        const MAX_AUTO_RECALL: usize = 5;

        let words: Vec<String> = user_text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric() && c != '-')
            .filter(|w| w.chars().count() >= 4 && !is_stopword(w))
            .map(str::to_string)
            .collect();
        if words.is_empty() {
            return Vec::new();
        }

        self.entries
            .iter()
            .rev() // neueste zuerst — die aktuellsten Fakten zählen am meisten
            .filter(|e| {
                let title = e.title.to_lowercase();
                let content = e.content.to_lowercase();
                words.iter().any(|w| {
                    title.contains(w.as_str())
                        || (w.chars().count() >= 5 && content.contains(w.as_str()))
                })
            })
            .take(MAX_AUTO_RECALL)
            .cloned()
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

/// Häufige deutsche Füllwörter ab 4 Zeichen (kürzere fallen schon am Längenfilter).
/// Verhindert, dass z.B. "eine" oder "nicht" als Suchwort gegen das Gedächtnis läuft.
fn is_stopword(word: &str) -> bool {
    const STOPWORDS: &[&str] = &[
        "aber", "alle", "allem", "allen", "aller", "alles", "also", "auch", "bist",
        "bitte", "brauche", "dann", "dass", "dein", "deine", "denn", "dich", "diese",
        "diesem", "diesen", "dieser", "dieses", "doch", "dort", "eine", "einem",
        "einen", "einer", "eines", "einfach", "etwas", "genau", "gerne", "habe",
        "haben", "hast", "heute", "hier", "immer", "jetzt", "kann", "kannst",
        "keine", "machen", "mache", "mein", "meine", "meinem", "meinen", "meiner",
        "mich", "morgen", "nach", "nein", "nicht", "noch", "nochmal", "oder",
        "schon", "sein", "seine", "sind", "soll", "sollst", "sollte", "viel",
        "wann", "waren", "warum", "weil", "welche", "welchen", "welcher", "wenn",
        "werden", "wieder", "wird", "wirklich", "woher", "wohin", "wurde", "würde",
    ];
    STOPWORDS.contains(&word)
}

fn memory_path() -> PathBuf {
    crate::config::data_dir().join("memory.json")
}

fn embeddings_path() -> PathBuf {
    crate::config::data_dir().join("memory_embeddings.json")
}

/// Der Text, der für einen Eintrag eingebettet wird: Titel + Inhalt zusammen.
pub fn embed_text(title: &str, content: &str) -> String {
    format!("{title}: {content}")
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

    #[test]
    fn auto_recall_matches_word_in_title() {
        let mut m = Memory::default();
        m.add("Drucker", "HP LaserJet im Arbeitszimmer, per USB angeschlossen.");
        m.add("Antwortstil", "Mag knappe, direkte Antworten.");

        let hits = m.recall_for_task("Warum funktioniert mein Drucker nicht mehr?");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Drucker");
    }

    #[test]
    fn auto_recall_matches_longer_word_in_content() {
        let mut m = Memory::default();
        m.add("Drucker", "HP LaserJet im Arbeitszimmer, per USB angeschlossen.");

        // "laserjet" (8 Zeichen) steht nur im Inhalt, nicht im Titel.
        let hits = m.recall_for_task("Wie richte ich den LaserJet neu ein?");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn auto_recall_ignores_stopwords_and_short_words() {
        let mut m = Memory::default();
        // "ist" steckt in "Distribution", "eine" in "Alleine-Einstellung" — ohne
        // Filter würden Füllwörter solche Einträge fälschlich hochspülen.
        m.add("Linux-Distribution", "Linux Mint 22.3 mit Cinnamon.");

        let hits = m.recall_for_task("Das ist doch nicht so schwer, oder?");
        assert!(hits.is_empty(), "Füllwörter dürfen keine Treffer erzeugen: {hits:?}");
    }

    #[test]
    fn auto_recall_caps_at_five_newest() {
        let mut m = Memory::default();
        for i in 0..8 {
            m.add(&format!("Projekt {i}"), &format!("Notizen zum Projekt Nummer {i}"));
        }
        let hits = m.recall_for_task("Was war noch mal mit dem Projekt?");
        assert_eq!(hits.len(), 5);
        assert_eq!(hits[0].title, "Projekt 7", "neueste zuerst");
    }

    #[test]
    fn auto_recall_empty_for_short_message() {
        let mut m = Memory::default();
        m.add("Drucker", "HP LaserJet");
        assert!(m.recall_for_task("ja").is_empty());
        assert!(m.recall_for_task("").is_empty());
    }

    #[test]
    fn semantic_recall_ranks_by_similarity_and_respects_threshold() {
        let mut m = Memory::default();
        m.add("Drucker", "HP LaserJet");
        m.add("Musik", "Hört gern Jazz");
        m.add("Ohne-Vektor", "Legacy-Eintrag");
        m.set_embedding("Drucker", vec![1.0, 0.0, 0.0]);
        m.set_embedding("Musik", vec![0.0, 1.0, 0.0]);

        // Anfrage zeigt fast in Drucker-Richtung.
        let query = vec![0.95, 0.05, 0.0];
        let hits = m.recall_semantic(&query, 3, 0.5);
        assert_eq!(hits.len(), 1, "Musik liegt unter der Schwelle, Legacy hat keinen Vektor");
        assert_eq!(hits[0].title, "Drucker");

        // Niedrigere Schwelle lässt beide durch, bestplatziert zuerst.
        let hits = m.recall_semantic(&query, 3, 0.0);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Drucker");
    }

    #[test]
    fn missing_embeddings_lists_only_entries_without_vector() {
        let mut m = Memory::default();
        m.add("A", "eins");
        m.add("B", "zwei");
        m.set_embedding("A", vec![1.0]);
        let missing = m.missing_embeddings();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].0, "B");
        assert_eq!(missing[0].1, "B: zwei");
    }
}
