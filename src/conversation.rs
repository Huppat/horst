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

/// Verdichtungsschwelle aus der echten Kontextgröße des Servers: `percent` % von n_ctx
/// (Nutzer-Einstellung, Standard 75). Der Rest des Fensters bleibt frei für
/// System-Prompt, Tool-Definitionen und die Tool-Ergebnisse des laufenden Tasks.
/// Prozent wird auf 30–95 geklemmt; Untergrenze 4.000 Tokens, damit winzige Kontexte
/// nicht in eine Dauer-Verdichtungsschleife laufen.
pub fn threshold_for_context(n_ctx_tokens: usize, percent: u8) -> usize {
    let percent = percent.clamp(30, 95) as usize;
    (n_ctx_tokens * percent / 100).max(4_000)
}

/// Der Speicherpfad für eine gegebene Workspace: `<workspace>/sessions/current.json`.
/// Jedes Verzeichnis hat damit automatisch seine eigene History — wie in Sancho.
pub fn conversation_path(workspace: &Path) -> PathBuf {
    workspace.join("sessions").join("current.json")
}

/// Marker des Aktions-Protokolls, das `finish_task` an gespeicherte Antworten anhängt.
pub const ACTION_BLOCK_MARKER: &str = "[Aktionen dieses Tasks";

/// Trennt eine gespeicherte Antwort in (Antworttext, Aktions-Block). Der Block ist
/// `None`, wenn keiner angehängt wurde.
pub fn split_action_block(content: &str) -> (&str, Option<&str>) {
    match content.find(ACTION_BLOCK_MARKER) {
        Some(idx) => {
            let (text, block) = content.split_at(idx);
            (text.trim_end(), Some(block.trim_end()))
        }
        None => (content, None),
    }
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

    /// Die jüngsten Turns für das Seeding der ModelHistory — mit HERAUSGEFILTERTEN
    /// Aktions-Protokollen. Die Blöcke bleiben in der Datei erhalten, aber das Modell
    /// bekommt sie nicht als Teil seiner eigenen früheren Antworten vorgesetzt: live
    /// beobachtet (2026-07-02) hat ein Modell das Format sonst nachgeahmt und
    /// Ausführungen nur noch vorgetäuscht. Die Information wandert stattdessen in den
    /// System-Prompt (siehe `recent_action_notes`).
    pub fn turns_for_model(&self) -> Vec<WireMessage> {
        self.turns
            .iter()
            .map(|t| {
                if t.role == "assistant" {
                    if let Some(c) = t.content.as_deref() {
                        let (text, block) = split_action_block(c);
                        if block.is_some() {
                            let mut cleaned = t.clone();
                            cleaned.content = Some(if text.is_empty() {
                                "(ohne Textantwort beendet)".to_string()
                            } else {
                                text.to_string()
                            });
                            return cleaned;
                        }
                    }
                }
                t.clone()
            })
            .collect()
    }

    /// Die jüngsten Aktions-Protokolle (älteste zuerst, höchstens `max`) — ohne den
    /// kopierbaren Marker, aufbereitet für den System-Prompt.
    pub fn recent_action_notes(&self, max: usize) -> Vec<String> {
        let mut notes: Vec<String> = self
            .turns
            .iter()
            .rev()
            .filter(|t| t.role == "assistant")
            .filter_map(|t| t.content.as_deref())
            .filter_map(|c| split_action_block(c).1)
            .take(max)
            .map(|block| {
                // "[Aktionen dieses Tasks — <Inhalt>]" → "<Inhalt>"
                block
                    .trim_start_matches(ACTION_BLOCK_MARKER)
                    .trim_start_matches([' ', '—', '-'])
                    .trim_end_matches(']')
                    .trim()
                    .to_string()
            })
            .collect();
        notes.reverse();
        notes
    }

    /// Der Text der zuletzt gespeicherten Assistenten-Antwort (die vorige Antwort),
    /// OHNE angehängtes Aktions-Protokoll — verglichen wird gegen frische Modell-
    /// Antworten, die den Block nie enthalten. Der aktuelle User-Turn wurde von
    /// ipc.rs bereits angehängt, liegt also danach.
    pub fn last_assistant_text(&self) -> Option<String> {
        self.turns
            .iter()
            .rev()
            .find(|t| t.role == "assistant")
            .and_then(|t| t.content.as_deref())
            .map(|c| split_action_block(c).0.to_string())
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
    fn threshold_follows_configured_percent() {
        assert_eq!(threshold_for_context(225_280, 75), 168_960);
        assert_eq!(threshold_for_context(225_280, 80), 180_224);
        assert_eq!(threshold_for_context(32_000, 60), 19_200);
    }

    #[test]
    fn threshold_clamps_unreasonable_percent() {
        assert_eq!(threshold_for_context(100_000, 5), 30_000, "unter 30 % → 30 %");
        assert_eq!(threshold_for_context(100_000, 99), 95_000, "über 95 % → 95 %");
    }

    #[test]
    fn threshold_has_a_floor_for_tiny_contexts() {
        assert_eq!(threshold_for_context(2_048, 75), 4_000);
        assert_eq!(threshold_for_context(0, 75), 4_000);
    }

    #[test]
    fn custom_threshold_changes_compaction_trigger() {
        let mut c = Conversation::default();
        c.set_compact_threshold(threshold_for_context(8_000, 60)); // → 4.800 Tokens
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
    fn turns_for_model_strips_action_blocks() {
        let mut c = Conversation::default();
        c.push_user("starte den server");
        c.push_assistant("Erledigt!\n\n[Aktionen dieses Tasks — Befehle ausgeführt: ./server &]");
        let turns = c.turns_for_model();
        assert_eq!(turns[1].content.as_deref(), Some("Erledigt!"));
        // Original in der Datei bleibt unverändert.
        assert!(c.turns[1].content.as_deref().unwrap().contains("[Aktionen dieses Tasks"));
    }

    #[test]
    fn turns_for_model_replaces_block_only_content() {
        let mut c = Conversation::default();
        c.push_assistant("[Aktionen dieses Tasks — Befehle ausgeführt: ls]");
        let turns = c.turns_for_model();
        assert_eq!(turns[0].content.as_deref(), Some("(ohne Textantwort beendet)"));
    }

    #[test]
    fn recent_action_notes_collects_latest_without_marker() {
        let mut c = Conversation::default();
        for i in 0..7 {
            c.push_assistant(&format!(
                "Antwort {i}\n\n[Aktionen dieses Tasks — Befehle ausgeführt: cmd{i}]"
            ));
        }
        let notes = c.recent_action_notes(5);
        assert_eq!(notes.len(), 5);
        assert_eq!(notes[0], "Befehle ausgeführt: cmd2", "älteste der letzten 5 zuerst");
        assert_eq!(notes[4], "Befehle ausgeführt: cmd6");
        assert!(notes.iter().all(|n| !n.contains("[Aktionen")));
    }

    #[test]
    fn last_assistant_text_strips_action_block() {
        let mut c = Conversation::default();
        c.push_assistant("Fertig.\n\n[Aktionen dieses Tasks — Befehle ausgeführt: make]");
        assert_eq!(c.last_assistant_text().as_deref(), Some("Fertig."));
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
