//! Gedächtnis-Werkzeuge: dauerhaft merken und gemerktes abrufen.

use serde_json::Value;

use super::Runner;

impl Runner {
    /// Speichert etwas dauerhaft im Langzeit-Gedächtnis — inklusive Bedeutungsvektor
    /// für den semantischen Abruf, falls der Server Embeddings liefert.
    pub(super) async fn execute_merke_dir(&self, args: &Value) -> String {
        // Pflichtfelder "titel"/"inhalt" sind bereits durch den Validierungs-Funnel geprüft.
        let titel = args["titel"].as_str().unwrap_or("").trim().to_string();
        let inhalt = args["inhalt"].as_str().unwrap_or("").trim().to_string();

        // Embedding VOR dem Lock holen (Mutex nie über await halten). Best effort:
        // ohne Embedding-Server wird der Eintrag trotzdem gespeichert.
        let embedding = crate::api::embeddings::embed(
            &self.config.api_base,
            &crate::memory::embed_text(&titel, &inhalt),
        )
        .await;

        let mut m = self.memory.lock().unwrap();
        m.add(&titel, &inhalt);
        if let Some(v) = embedding {
            m.set_embedding(&titel, v);
        }
        match m.save() {
            Ok(_) => format!("Gemerkt: {titel}"),
            Err(e) => format!("FEHLER beim Speichern: {e}"),
        }
    }

    /// Holt gemerkte Informationen aus dem Langzeit-Gedächtnis.
    pub(super) fn execute_erinnere_dich(&self, args: &Value) -> String {
        // Pflichtfeld "thema" ist bereits durch den Validierungs-Funnel geprüft.
        let thema = args["thema"].as_str().unwrap_or("").trim();
        let hits = self.memory.lock().unwrap().recall(thema);
        if hits.is_empty() {
            return format!("Nichts zu '{thema}' im Gedächtnis gefunden.");
        }
        let mut out = String::new();
        for e in hits.iter().take(5) {
            out.push_str(&format!("[{}] {}\n", e.title, e.content));
        }
        out
    }
}
