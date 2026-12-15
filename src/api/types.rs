use serde::{Deserialize, Serialize};
use serde_json::Value;


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    // Wird intern als geparstes Value gehalten (leichter zu verarbeiten), muss beim
    // Zurücksenden an den Server aber wieder als JSON-String kodiert werden — die
    // OpenAI-Spec verlangt hier einen String, kein Objekt. OpenRouter/llama.cpp
    // akzeptieren zwar auch ein rohes Objekt, ein strengerer Anbieter lehnt es aber
    // hart ab (live verifiziert 2026-07-05 gegen Groq: "value must be a string") —
    // die spec-konforme Form ist daher immer die sicherere Wahl.
    #[serde(default, serialize_with = "serialize_arguments_as_json_string")]
    pub arguments: Value,
}

fn serialize_arguments_as_json_string<S>(value: &Value, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    let encoded = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string());
    serializer.serialize_str(&encoded)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default = "default_tool_type")]
    pub kind: String,
    pub function: FunctionCall,
}

fn default_tool_type() -> String {
    "function".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireMessage {
    pub role: String,
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Der Denktext, den das Modell in dieser assistant-Runde gedacht hat. Seit 0.1.240
    /// wird er nicht mehr verworfen, sondern den letzten zwei assistant-Turns
    /// mitgegeben (siehe `ModelHistory::request_messages`) — lokale Modelle (llama.cpp,
    /// Strata) lesen `reasoning_content` und setzen es in die Thinking-Region ihres
    /// Chat-Templates, statt den alten Denktext nur aus der Antwort raten zu müssen.
    /// `skip_serializing_if` stellt sicher, dass das Feld in keiner Anfrage auftaucht,
    /// für die kein Denktext erhoben wurde (OpenRouter liefert mit `exclude: true`
    /// ohnehin keinen).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
}

impl WireMessage {
    pub fn text(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
            reasoning_content: None,
        }
    }

    pub fn assistant_tool_call(tool_call: ToolCall) -> Self {
        Self {
            role: "assistant".to_string(),
            content: None,
            tool_calls: Some(vec![tool_call]),
            tool_call_id: None,
            name: None,
            reasoning_content: None,
        }
    }

    /// assistant-Turn mit Denktext (siehe `WireMessage::reasoning_content`).
    pub fn with_reasoning(mut self, reasoning: impl Into<String>) -> Self {
        self.reasoning_content = Some(reasoning.into());
        self
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: Some(tool_call_id.into()),
            name: Some(name.into()),
            reasoning_content: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolDefinition {
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ToolFunctionDefinition,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolFunctionDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}


#[derive(Debug, Clone)]
pub struct ModelResponse {
    pub content: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub finish_reason: Option<String>,
    /// Echte Token-Zählung des Servers für diese Anfrage (None, wenn nicht geliefert).
    pub usage: Option<UsageInfo>,
    /// Provider-Dialekt-Auffälligkeit (z.B. Modell steckt Antworttext trotz abgeschalteten
    /// Reasonings ins `reasoning`-Feld statt `content`) — der Runner sendet das bei Bedarf
    /// zusätzlich als `BackendMsg::DialectWarning` über IPC (vorher nur `tracing::warn!`).
    pub dialect_warning: Option<String>,
    /// Der komplette Denktext dieser Runde (aus den `reasoning`-/`reasoning_content`-
    /// Stream-Häppchen), abgeschnitten auf die letzten `REASONING_KEEP_CHARS` Zeichen.
    /// Bis 0.1.239 wurde dieser Text nur gezählt und verworfen. Er ist NUR für die
    /// Denk-Leiste der Oberfläche und die zwei-Runden-Rückgabe an das Modell da — er
    /// wird nie in die Conversation geschrieben und nie auf der Festplatte gespeichert.
    pub reasoning: Option<String>,
}

// Used by vision.rs for non-streaming image description responses.
#[derive(Debug, Deserialize)]
pub struct ChatChoice {
    pub message: ChatResponseMessage,
}

#[derive(Debug, Deserialize)]
pub struct ChatResponseMessage {
    #[serde(default)]
    pub content: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChatResponse {
    pub choices: Vec<ChatChoice>,
}

// --- Streaming (SSE) types ---

#[derive(Deserialize)]
pub struct StreamChunk {
    /// Der finale usage-Chunk hat leere/fehlende choices — deshalb default.
    #[serde(default)]
    pub choices: Vec<StreamChoice>,
    /// Echte Token-Zählung des Servers (kommt im letzten Chunk, wenn der Request
    /// stream_options.include_usage setzt — tut Horst).
    #[serde(default)]
    pub usage: Option<UsageInfo>,
}

/// Token-Verbrauch einer einzelnen Modell-Anfrage laut Server.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct UsageInfo {
    /// Eingabe-Tokens laut Server. Zählen seit 0.1.241 in die Gesamtsumme der Statuszeile
    /// mit — davor wurden sie zwar mitgelesen, aber nie weitergegeben.
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    /// Unterfeld des Servers, seit dieser Änderung auch im Debug-Protokoll: der Teil der
    /// Eingabe, den der Server aus seinem Prompt-Cache wiederverwendet hat.
    #[serde(default)]
    pub prompt_tokens_details: Option<PromptTokensDetails>,
}

/// Das `prompt_tokens_details`-Unterfeld der Server-Usage.
#[derive(Deserialize, Clone, Debug, Default)]
pub struct PromptTokensDetails {
    /// Aus dem Prompt-Cache wiederverwendete Eingabe-Tokens. Der entscheidende Wert bei
    /// leeren Antworten: live gemessen am 15.12.2026 antwortet Strata auf **dieselbe** Anfrage
    /// kalt mit 1097 Zeichen Text, warm (`cached_tokens: 10315` von 10320) dagegen 13 von
    /// 14 Mal mit nur Denktext und `finish_reason: stop`. Ohne diese Zahl ist eine aus dem
    /// Cache beantwortete Runde im Protokoll nicht von einer frischen zu unterscheiden.
    #[serde(default)]
    pub cached_tokens: u64,
}

impl UsageInfo {
    /// Was diese Anfrage insgesamt gekostet hat — der Wert hinter "Gesamt" in der
    /// Statuszeile. Der Server nennt ihn `total_tokens`; zusammenzählen tut dasselbe
    /// (und ist unabhängig davon, ob ein Provider das Feld liefert).
    pub fn total(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }

    /// Wie viele Eingabe-Tokens der Server aus seinem Prompt-Cache genommen hat. 0, wenn
    /// er das Unterfeld nicht liefert (manche Provider tun das nicht).
    pub fn cached_tokens(&self) -> u64 {
        self.prompt_tokens_details
            .as_ref()
            .map(|d| d.cached_tokens)
            .unwrap_or(0)
    }
}

#[derive(Deserialize)]
pub struct StreamChoice {
    pub delta: StreamDelta,
    #[serde(default)]
    pub finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct StreamDelta {
    pub content: Option<String>,
    pub tool_calls: Option<Vec<StreamToolCallDelta>>,
    /// Denk-Text von Reasoning-Modellen: OpenRouter nennt das Feld `reasoning`
    /// (bzw. `reasoning_details`), llama.cpp/Strata `reasoning_content`. Geht nie als
    /// Antwort-Text durch — seit 0.1.240 wird er trotzdem gesammelt und live als
    /// `BackendMsg::ReasoningDelta` an die Denk-Leiste der Oberfläche gegeben.
    #[serde(alias = "reasoning_content")]
    pub reasoning: Option<String>,
}

#[derive(Deserialize)]
pub struct StreamToolCallDelta {
    pub index: usize,
    pub id: Option<String>,
    pub function: Option<StreamFunctionDelta>,
}

#[derive(Deserialize)]
pub struct StreamFunctionDelta {
    pub name: Option<String>,
    pub arguments: Option<String>,
}
