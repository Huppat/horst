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

        // Das Langzeitgedächtnis ist EINE Datei pro Rechner und wird in jedem Projekt
        // abgerufen. Was nur dieses Projekt angeht, wandert damit in alle anderen —
        // live beobachtet am 15./16.12.2026: ein gemerkter Projekteintrag
        // („Projekt Savannen-Elefant in …/prompts/fant/") zog eine Aufgabe in einen
        // anderen Projektordner, und die Arbeitsordner-Regel eines ganz anderen Projekts
        // stand ebenfalls im Prompt.
        if let Some(verweis) = self.projekt_verweis_im_text(&titel, &inhalt) {
            return format!(
                "NICHT gemerkt: „{titel}“ betrifft nur das aktuelle Projekt ({verweis}). \
                Das Langzeit-Gedächtnis gilt für alle Projekte auf diesem Rechner. Grundlegendes \
                zu Nutzer, Rechner, Laufwerken oder dauerhaften Regeln kann ich merken; \
                Projekt-Einzelheiten bleiben bei der Aufgabe — ihre Fakten stehen schon in \
                sessions/facts.json."
            );
        }

        // Embedding VOR dem Lock holen (Mutex nie über await halten). Best effort:
        // ohne Embedding-Server wird der Eintrag trotzdem gespeichert.
        let embedding = crate::api::embeddings::embed(
            self.config.embedding_url(),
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

    /// Findet einen Verweis auf das aktuelle Projekt im Merk-Text: ein Pfad im Workspace
    /// oder ein Pfad, dessen ein Ordner dem Namen des aktuellen Projektordners entspricht.
    /// Bewusst grob — es geht um die eine Frage: gehört das hier nur zu diesem Projekt?
    fn projekt_verweis_im_text(&self, titel: &str, inhalt: &str) -> Option<String> {
        let text = format!("{titel} {inhalt}");
        let workspace = self.workspace.display().to_string();
        if workspace.len() < 2 {
            return None;
        }
        let name = self
            .workspace
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        for pfad in absolute_pfade(&text) {
            if pfad.starts_with(&workspace) {
                return Some(pfad);
            }
            if name.len() >= 3 {
                for teil in pfad.split('/') {
                    if teil.to_lowercase() == name {
                        return Some(format!("Ordner des aktuellen Projekts: {pfad}"));
                    }
                }
            }
        }
        None
    }

    /// Lädt eine Anleitung (Skill) aus ~/.local/share/horst/skills/ in den Kontext.
    pub(super) fn execute_lies_anleitung(&self, args: &Value) -> String {
        // Pflichtfeld "name" ist bereits durch den Validierungs-Funnel geprüft.
        let name = args["name"].as_str().unwrap_or("").trim();
        match crate::skills::read_skill(name) {
            Some(content) => format!(
                "Anleitung '{name}' — folge ihr jetzt Schritt für Schritt:\n\n{content}"
            ),
            None => {
                let available = crate::skills::list_skills().join(", ");
                format!("FEHLER: Anleitung '{name}' nicht gefunden. Verfügbar: {available}")
            }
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

/// Alle absoluten Pfade aus einem Text, so wie sie in Prosa stehen (/pfad/ordner, auch
/// mitten im Satz). Wortgrenzen werden beachtet, damit aus „und zwar/somit" kein Pfad wird.
fn absolute_pfade(text: &str) -> Vec<String> {
    let zeichen: Vec<char> = text.chars().collect();
    let mut pfade = Vec::new();
    let mut index = 0;
    while index < zeichen.len() {
        let vorher_ok = index == 0
            || !(zeichen[index - 1].is_alphanumeric() || zeichen[index - 1] == '/');
        if zeichen[index] == '/' && vorher_ok {
            let mut ende = index;
            while ende < zeichen.len()
                && (zeichen[ende] == '/'
                    || zeichen[ende].is_alphanumeric()
                    || zeichen[ende] == '.'
                    || zeichen[ende] == '_'
                    || zeichen[ende] == '-')
            {
                ende += 1;
            }
            let pfad: String = zeichen[index..ende].iter().collect();
            if pfad.len() > 1 {
                pfade.push(pfad);
            }
            index = ende;
            continue;
        }
        index += 1;
    }
    pfade
}
