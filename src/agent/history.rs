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

        // Entscheidungs-Sätze (komprimierter Denktext vergangener Tasks) stehen in einem
        // EIGENEN Block, getrennt von den Fakten. Grund: Horst hat die Erfahrung gemacht,
        // dass wörtlich übernommene Modelltexte im System-Prompt Nachsprech-Imitation
        // auslösen. Als klar als Hintergrund markierte Sätze — nicht als Zitat — sind sie
        // Information über die bisherige Entscheidungslage, kein Text zum Wiederholen.
        let decisions: Vec<&crate::agent::fact_store::Fact> = facts
            .facts
            .iter()
            .filter(|f| f.category == crate::agent::fact_store::DECISION_CATEGORY)
            .collect();
        let regular: Vec<&crate::agent::fact_store::Fact> = facts
            .facts
            .iter()
            .filter(|f| f.category != crate::agent::fact_store::DECISION_CATEGORY)
            .collect();

        if !regular.is_empty() {
            system.push_str("\n\nBekannte Fakten aus früheren Kompaktierungen (bitte nicht widersprechen):");
            for fact in regular {
                system.push_str(&format!("\n- [{}] {}", fact.category, fact.text));
            }
        }

        if !decisions.is_empty() {
            system.push_str(
                "\n\nEntscheidungen aus früheren Runden (Hintergrund für dein Urteil, \
                 kein Text zum Nachsprechen):",
            );
            for fact in decisions {
                system.push_str(&format!("\n- {}", fact.text));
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
        keep_recent_reasoning(&mut messages);
        crate::agent::context_janitor::prune_context(messages)
    }

    /// `reasoning`: der Denktext der Runde, die diesen Tool-Aufruf hervorgebracht hat
    /// (`None`, wenn keiner erhoben wurde oder er schon an den ersten assistant-Turn
    /// dieser Runde gehängt wurde — siehe `WireMessage::reasoning_content`).
    pub fn commit_tool_call(&mut self, tool_call: ToolCall, reasoning: Option<String>) {
        let message = WireMessage::assistant_tool_call(tool_call);
        self.messages.push(match reasoning {
            Some(text) => message.with_reasoning(text),
            None => message,
        });
    }

    pub fn commit_tool_result(&mut self, tool_call_id: &str, name: &str, content: String) {
        self.messages
            .push(WireMessage::tool_result(tool_call_id, name, content));
    }

    /// `reasoning`: siehe `commit_tool_call`.
    pub fn commit_final_text(&mut self, content: String, reasoning: Option<String>) {
        let message = WireMessage::text("assistant", content);
        self.messages.push(match reasoning {
            Some(text) => message.with_reasoning(text),
            None => message,
        });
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

/// Wie viele assistant-Turns ihren Denktext zurückbekommen. Zwei Runden — bewusst vom
/// Nutzer entschieden (2026-10-27: "zwei Runden, das mitzuschicken, wieder im Kontext,
/// ist okay. Das ist vor allem bei lokalen Modellen dann hilfreich"): ein lokales Modell
/// sieht so seinen eigenen Gedankengang der letzten beiden Schritte, statt ihn aus der
/// nackten Antwort neu raten zu müssen. Ältere Denktexte werden verworfen — sie kosten
/// nur Kontext, und was davon wichtig war, steht längst in der Zusammenfassung oder den
/// Fakten.
const REASONING_ECHO_TURNS: usize = 2;

/// Wie viel Denktext pro zurückgegebenem Turn höchstens mitgeht (jeweils das ENDE —
/// die Entscheidung steht am Schluss eines Gedankengangs, nicht sein Anfang).
/// 1500 Zeichen ≈ 550 Tokens, mal zwei Runden: gut vertretbar gegenüber dem
/// gemessenen Bedarf des eigentlichen Verlaufs.
const REASONING_ECHO_MAX_CHARS: usize = 1500;

/// Setzt in einer Anfrage-Kopie den Denktext nur noch auf die letzten
/// `REASONING_ECHO_TURNS` assistant-Turns und kürzt ihn auf das Ende. Läuft vor
/// `prune_context`, damit der Janitor das Ergebnis der Kürzung sieht.
/// Der gespeicherte Verlauf (`self.messages`) bleibt dabei unangetastet: die Kürzung
/// passiert ausschließlich an der Kopie, die tatsächlich ans Modell geht.
fn keep_recent_reasoning(messages: &mut Vec<WireMessage>) {
    let has_reasoning: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == "assistant" && m.reasoning_content.is_some())
        .map(|(index, _)| index)
        .collect();

    let keep_from = has_reasoning.len().saturating_sub(REASONING_ECHO_TURNS);
    for (position, index) in has_reasoning.iter().enumerate() {
        let message = &mut messages[*index];
        if position < keep_from {
            message.reasoning_content = None;
            continue;
        }
        let Some(text) = message.reasoning_content.as_deref() else {
            continue;
        };
        let chars: Vec<char> = text.chars().collect();
        if chars.len() <= REASONING_ECHO_MAX_CHARS {
            continue;
        }
        // Ende behalten, an der Wortgrenze einsteigen, damit kein halbes Wort anfängt.
        let mut start = chars.len() - REASONING_ECHO_MAX_CHARS;
        while start + 1 < chars.len() && !chars[start].is_whitespace() {
            start += 1;
        }
        let tail: String = chars[start..].iter().collect();
        message.reasoning_content = Some(format!("…{tail}"));
    }
}
