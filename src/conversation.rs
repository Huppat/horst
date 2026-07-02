/// Persistenter Gesprächsverlauf für Horst.
///
/// Hält eine rollierende Zusammenfassung (`summary`) plus die jüngsten Turns
/// (`turns`) und speichert beides dauerhaft in ~/.config/horst/conversation.json.
/// Wird der Verlauf zu lang, werden die ältesten Turns per KI in die Zusammenfassung
/// gefaltet (der eigentliche LLM-Aufruf passiert im Runner, hier nur die Logik).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::api::types::WireMessage;

/// Fallback-Schwelle, wenn die echte Kontextgröße des Servers nicht abfragbar ist
/// (z.B. OpenRouter). Mangels echtem Tokenizer über Zeichen ÷ 4 geschätzt.
pub const COMPACT_THRESHOLD_TOKENS: usize = 120_000;
const CHARS_PER_TOKEN: usize = 4;

/// Verdichtungsschwelle aus der echten Kontextgröße des Servers: 60 % von n_ctx.
/// Der Rest des Fensters bleibt frei für System-Prompt, Tool-Definitionen und die
/// Tool-Ergebnisse des laufenden Tasks. Untergrenze 4.000 Tokens, damit winzige
/// Kontexte nicht in eine Dauer-Verdichtungsschleife laufen.
pub fn threshold_for_context(n_ctx_tokens: usize) -> usize {
    (n_ctx_tokens * 6 / 10).max(4_000)
}

/// Der Speicherpfad für eine gegebene Workspace: `<workspace>/sessions/current.json`.
/// Jedes Verzeichnis hat damit automatisch seine eigene History — wie in Sancho.
pub fn conversation_path(workspace: &Path) -> PathBuf {
    workspace.join("sessions").join("current.json")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub turns: Vec<WireMessage>,
    /// Pfad der Datei — wird nicht serialisiert, nur zur Laufzeit genutzt.
    #[serde(skip)]
    path: PathBuf,
    /// Verdichtungsschwelle in Tokens — zur Laufzeit aus der echten Kontextgröße des
    /// Servers gesetzt (siehe `threshold_for_context`), sonst der Fallback.
    #[serde(skip, default = "default_threshold")]
    compact_threshold_tokens: usize,
}

fn default_threshold() -> usize {
    COMPACT_THRESHOLD_TOKENS
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            summary: String::new(),
            turns: Vec::new(),
            path: PathBuf::new(),
            compact_threshold_tokens: COMPACT_THRESHOLD_TOKENS,
        }
    }
}

impl Conversation {
    pub fn load(workspace: &Path) -> Self {
        let path = conversation_path(workspace);
        let mut conv: Conversation = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        conv.path = path;
        conv
    }

    pub fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn push_user(&mut self, text: &str) {
        self.turns.push(WireMessage::text("user", text));
    }

    pub fn push_assistant(&mut self, text: &str) {
        self.turns.push(WireMessage::text("assistant", text));
    }

    /// Die jüngsten Turns für das Seeding der ModelHistory.
    pub fn recent_turns(&self) -> Vec<WireMessage> {
        self.turns.clone()
    }

    /// Der Text der zuletzt gespeicherten Assistenten-Antwort (die vorige Antwort).
    /// Der aktuelle User-Turn wurde von ipc.rs bereits angehängt, liegt also danach.
    /// Wird genutzt, um eine Ankündigungs-Schleife über Task-Grenzen zu erkennen.
    pub fn last_assistant_text(&self) -> Option<String> {
        self.turns
            .iter()
            .rev()
            .find(|t| t.role == "assistant")
            .and_then(|t| t.content.clone())
    }

    /// Grobe Token-Schätzung über die Zeichenzahl von Zusammenfassung + Turns.
    pub fn estimated_tokens(&self) -> usize {
        let chars = self.summary.chars().count()
            + self
                .turns
                .iter()
                .filter_map(|t| t.content.as_deref())
                .map(|c| c.chars().count())
                .sum::<usize>();
        chars / CHARS_PER_TOKEN
    }

    /// Muss verdichtet werden? Erst bei echtem Kontext-Druck (Schwelle siehe
    /// `set_compact_threshold` bzw. Fallback `COMPACT_THRESHOLD_TOKENS`).
    pub fn needs_compaction(&self) -> bool {
        self.estimated_tokens() > self.compact_threshold_tokens
    }

    /// Setzt die Verdichtungsschwelle (in Tokens) — z.B. aus der per /props
    /// abgefragten Kontextgröße des lokalen llama.cpp-Servers.
    pub fn set_compact_threshold(&mut self, tokens: usize) {
        self.compact_threshold_tokens = tokens;
    }

    /// Entfernt die älteste Hälfte der Turns und gibt sie zurück (zum Falten in die
    /// Zusammenfassung). Großzügig, damit nicht gleich wieder verdichtet werden muss.
    pub fn take_oldest_for_compaction(&mut self) -> Vec<WireMessage> {
        let n = (self.turns.len() / 2).max(1);
        self.turns.drain(..n).collect()
    }

    /// Setzt die rollierende Zusammenfassung (nach dem KI-Faltungsschritt).
    pub fn set_summary(&mut self, summary: String) {
        self.summary = summary;
    }

    /// Löscht den kompletten Gesprächsverlauf (Turns + Zusammenfassung). Für den
    /// "Verlauf löschen"-Knopf im Einstellungs-Panel — der Nutzer kann so jederzeit
    /// selbst aufräumen, ohne die Sitzungsdatei von Hand anfassen zu müssen.
    pub fn clear(&mut self) {
        self.summary.clear();
        self.turns.clear();
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_compaction_for_short_conversation() {
        let mut c = Conversation::default();
        for i in 0..20 {
            c.push_user(&format!("eine ganz normale frage nummer {i}"));
        }
        // Wenige tausend Zeichen → weit unter 120k Tokens, keine Verdichtung.
        assert!(!c.needs_compaction());
    }

    #[test]
    fn compaction_when_token_threshold_exceeded() {
        let mut c = Conversation::default();
        // Ein Turn mit > 120k Tokens (≈ > 480k Zeichen) löst Verdichtung aus.
        c.push_user(&"x".repeat(CHARS_PER_TOKEN * COMPACT_THRESHOLD_TOKENS + 100));
        assert!(c.needs_compaction());
    }

    #[test]
    fn threshold_is_sixty_percent_of_context() {
        assert_eq!(threshold_for_context(225_280), 135_168);
        assert_eq!(threshold_for_context(32_000), 19_200);
        assert_eq!(threshold_for_context(8_000), 4_800);
    }

    #[test]
    fn threshold_has_a_floor_for_tiny_contexts() {
        assert_eq!(threshold_for_context(2_048), 4_000);
        assert_eq!(threshold_for_context(0), 4_000);
    }

    #[test]
    fn custom_threshold_changes_compaction_trigger() {
        let mut c = Conversation::default();
        c.set_compact_threshold(threshold_for_context(8_000)); // → 4.800 Tokens
        // ~5.000 Tokens Verlauf: unter dem 120k-Fallback, über der Server-Schwelle.
        c.push_user(&"x".repeat(CHARS_PER_TOKEN * 5_000));
        assert!(c.needs_compaction(), "kleine Server-Kontexte müssen früher verdichten");

        c.set_compact_threshold(COMPACT_THRESHOLD_TOKENS);
        assert!(!c.needs_compaction(), "mit Fallback-Schwelle noch kein Druck");
    }

    #[test]
    fn last_assistant_text_finds_previous_reply() {
        let mut c = Conversation::default();
        c.push_user("erste frage");
        c.push_assistant("erste antwort");
        c.push_user("ja"); // aktueller User-Turn liegt danach
        assert_eq!(c.last_assistant_text().as_deref(), Some("erste antwort"));
    }

    #[test]
    fn last_assistant_text_none_without_assistant() {
        let mut c = Conversation::default();
        c.push_user("nur eine frage");
        assert_eq!(c.last_assistant_text(), None);
    }

    #[test]
    fn take_oldest_drains_half() {
        let mut c = Conversation::default();
        for i in 0..20 {
            c.push_user(&format!("t{i}"));
        }
        let folded = c.take_oldest_for_compaction();
        assert_eq!(folded.len(), 10); // älteste Hälfte
        assert_eq!(c.turns.len(), 10);
        assert_eq!(folded[0].content.as_deref(), Some("t0"));
        assert_eq!(c.turns[0].content.as_deref(), Some("t10"));
    }
}
