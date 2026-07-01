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
    pub fn with_history(system_prompt: String, summary: &str, prior_turns: Vec<WireMessage>) -> Self {
        let mut messages = Vec::with_capacity(prior_turns.len() + 1);
        // Die Zusammenfassung MUSS in dieselbe (einzige) system-Message — viele
        // Chat-Templates (u.a. Qwen) erlauben nur eine system-Message am Anfang.
        let system = if summary.trim().is_empty() {
            system_prompt
        } else {
            format!(
                "{system_prompt}\n\nBisheriger Gesprächskontext (Zusammenfassung früherer Turns):\n{summary}"
            )
        };
        messages.push(WireMessage::text("system", system));
        messages.extend(prior_turns);
        Self { messages }
    }

    pub fn request_messages(&self, temporary_instruction: Option<&str>) -> Vec<WireMessage> {
        let mut messages = self.messages.clone();
        if let Some(instruction) = temporary_instruction {
            if let Some(system_message) = messages.first_mut() {
                let content = system_message.content.get_or_insert_with(String::new);
                content.push_str("\n\nTemporary recovery instruction for this request only: ");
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

    /// Einen Hinweis als User-Turn anhängen (z.B. bei erkannter Wiederholungs-Schleife),
    /// damit das Modell ihn in der nächsten Runde sieht.
    pub fn commit_user_message(&mut self, content: String) {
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

#[cfg(test)]
mod tests {
    use super::ModelHistory;
    use crate::api::types::WireMessage;

    fn seeded(system: &str, user_task: &str) -> ModelHistory {
        ModelHistory::with_history(
            system.to_string(),
            "",
            vec![WireMessage::text("user", user_task)],
        )
    }

    #[test]
    fn compact_trims_largest_old_tool_result_and_protects_recent() {
        let mut history = seeded("system", "task");
        let big = "x".repeat(5000);
        history.commit_tool_result("a", "read_file", big); // index 2 (old, large)
        history.commit_tool_result("b", "read_file", "small1".to_string()); // 3
        history.commit_tool_result("c", "read_file", "small2".to_string()); // 4
        history.commit_tool_result("d", "read_file", "small3".to_string()); // 5 (recent)

        let freed = history.compact_for_overflow(1000);
        assert!(freed >= 4000, "should free the big old result, freed={freed}");

        let messages = history.request_messages(None);
        assert_eq!(messages[0].content.as_deref(), Some("system"));
        assert!(messages[2].content.as_deref().unwrap().contains("\"trimmed\":true"));
        assert_eq!(messages[5].content.as_deref(), Some("small3")); // recent protected
    }

    #[test]
    fn compact_returns_zero_when_nothing_to_trim() {
        let mut history = seeded("system", "task");
        assert_eq!(history.compact_for_overflow(1000), 0);
    }

    #[test]
    fn with_history_seeds_system_plus_replayed_turns() {
        let prior = vec![
            WireMessage::text("user", "FreeCAD installieren"),
            WireMessage::text("assistant", "Soll ich starten?"),
            WireMessage::text("user", "ja"),
        ];
        let history = ModelHistory::with_history("system".to_string(), "", prior);
        let messages = history.request_messages(None);
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0].role, "system");
        // The assistant question precedes the "ja" so the model can bind it.
        assert_eq!(messages[2].role, "assistant");
        assert_eq!(messages[3].content.as_deref(), Some("ja"));
    }
}
