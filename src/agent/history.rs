use crate::agent::fact_store::FactStore;
use crate::api::types::{ToolCall, WireMessage};

#[derive(Debug, Clone)]
pub struct ModelHistory {
    messages: Vec<WireMessage>,
}

impl ModelHistory {
    /// Seed a fresh task history from the persistent conversation thread: the system
    /// prompt followed by the replayed recent turns (real user/assistant messages).
    /// The last replayed turn is the current user message, so a short follow-up like
    /// "ja" sits directly after the assistant question it answers.
    pub fn with_history(
        system_prompt: String,
        facts: &FactStore,
        summary: &str,
        prior_turns: Vec<WireMessage>,
    ) -> Self {
        let mut messages = Vec::with_capacity(prior_turns.len() + 1);

        let mut system = system_prompt;

        if let Some(goal) = facts.goal.as_deref().filter(|g| !g.trim().is_empty()) {
            system.push_str(&format!("\n\nProjektziel: {goal}"));
        }

        if !facts.facts.is_empty() {
            system.push_str("\n\nBekannte Fakten aus früheren Kompaktierungen (bitte nicht widersprechen):");
            for fact in &facts.facts {
                system.push_str(&format!("\n- [{}] {}", fact.category, fact.text));
            }
        }

        // Die Zusammenfassung MUSS in dieselbe (einzige) system-Message — viele
        // Chat-Templates (u.a. Qwen) erlauben nur eine system-Message am Anfang.
        if !summary.trim().is_empty() {
            system.push_str(&format!(
                "\n\nBisheriger Gesprächskontext (Zusammenfassung früherer Turns):\n{summary}"
            ));
        }

        messages.push(WireMessage::text("system", system));
        messages.extend(prior_turns);
        Self { messages }
    }

    pub fn request_messages(&self, temporary_instruction: Option<&str>) -> Vec<WireMessage> {
        let mut messages = self.messages.clone();
        if let Some(instruction) = temporary_instruction {
            if let Some(system_message) = messages.first_mut() {
                let content = system_message.content.get_or_insert_with(String::new);
                content.push_str("\n\n");
                content.push_str(instruction);
            }
        }
        crate::agent::context_janitor::prune_context(messages)
    }

    pub fn commit_tool_call(&mut self, tool_call: ToolCall) {
        self.messages
            .push(WireMessage::assistant_tool_call(tool_call));
    }

    pub fn commit_tool_result(&mut self, tool_call_id: &str, name: &str, content: String) {
        self.messages
            .push(WireMessage::tool_result(tool_call_id, name, content));
    }

    pub fn commit_final_text(&mut self, content: String) {
        self.messages.push(WireMessage::text("assistant", content));
    }

    /// Committet eine echte `user`-Nachricht (nicht nur einen System-Prompt-Anhang) —
    /// genutzt für die Retry-Eskalation: das Modell soll seine eigene gescheiterte
    /// Antwort (via `commit_final_text` direkt davor) als echten vorigen Turn sehen,
    /// gefolgt von einer echten neuen Nutzer-Nachricht mit der Korrektur. Ein bloßer
    /// System-Prompt-Anhang wurde vom Modell wiederholt ignoriert, weil es seine eigene
    /// vorige (gescheiterte) Antwort nie im Kontext sah — jede Retry-Runde war für das
    /// Modell praktisch die erste. Ein echter User-Turn wirkt nachweislich zuverlässiger
    /// (dasselbe Muster wie bei der Aufgeben-Rezündung, live beobachtet 2026-07-12).
    pub fn commit_user_nudge(&mut self, content: String) {
        self.messages.push(WireMessage::text("user", content));
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Recover from a context-window overflow by permanently trimming the largest
    /// OLD tool-result messages until at least `free_chars_target` characters have
    /// been removed. The system prompt (index 0) and the most recent messages are
    /// protected so the current step stays intact. Returns the number of characters
    /// freed (0 if there is nothing left to trim).
    pub fn compact_for_overflow(&mut self, free_chars_target: usize) -> usize {
        const KEEP_RECENT: usize = 3;
        let n = self.messages.len();
        if n <= 1 + KEEP_RECENT {
            return 0;
        }
        let protected_from = n - KEEP_RECENT;
        let mut freed = 0usize;

        loop {
            let mut largest: Option<(usize, usize)> = None;
            for i in 1..protected_from {
                let message = &self.messages[i];
                if message.role != "tool" {
                    continue;
                }
                if let Some(content) = message.content.as_deref() {
                    let len = content.len();
                    // Skip already-trimmed placeholders (they are short).
                    if len > OVERFLOW_TRIM_NOTE.len() + 64
                        && largest.map_or(true, |(_, best)| len > best)
                    {
                        largest = Some((i, len));
                    }
                }
            }

            match largest {
                Some((index, len)) => {
                    self.messages[index].content = Some(OVERFLOW_TRIM_NOTE.to_string());
                    freed += len.saturating_sub(OVERFLOW_TRIM_NOTE.len());
                    if freed >= free_chars_target {
                        break;
                    }
                }
                None => break,
            }
        }

        freed
    }
}

const OVERFLOW_TRIM_NOTE: &str =
    "{\"trimmed\":true,\"note\":\"older tool result removed to fit the context window\"}";
