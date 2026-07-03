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
/// Jedes Verzeichnis hat damit automatisch seine eigene History .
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
