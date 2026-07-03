use serde::{Deserialize, Serialize};
use serde_json::Value;


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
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
}

impl WireMessage {
    pub fn text(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant_tool_call(tool_call: ToolCall) -> Self {
        Self {
            role: "assistant".to_string(),
            content: None,
            tool_calls: Some(vec![tool_call]),
            tool_call_id: None,
            name: None,
        }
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
    /// Eingabe-Tokens laut Server. Wird aktuell nicht angezeigt (die Statuszeile
    /// zeigt nur completion_tokens), aber bewusst mitgelesen — z.B. für eine spätere
    /// Kontext-Auslastungsanzeige.
    #[serde(default)]
    #[allow(dead_code)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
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
    /// Denk-Text von Reasoning-Modellen: OpenRouter nennt das Feld `reasoning`,
    /// llama.cpp `reasoning_content`. Wird nur für die Diagnose gezählt — geht
    /// nie als Antwort-Text durch.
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

#[cfg(test)]
mod tests {
    use super::StreamChunk;

    #[test]
    fn parses_final_usage_chunk_with_empty_choices() {
        let chunk: StreamChunk = serde_json::from_str(
            r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":42,"total_tokens":52}}"#,
        )
        .unwrap();
        let usage = chunk.usage.expect("usage muss geparst werden");
        assert_eq!(usage.prompt_tokens, 10);
        assert_eq!(usage.completion_tokens, 42);
        assert!(chunk.choices.is_empty());
    }

    #[test]
    fn parses_usage_chunk_without_choices_field() {
        let chunk: StreamChunk =
            serde_json::from_str(r#"{"usage":{"prompt_tokens":1,"completion_tokens":2}}"#).unwrap();
        assert_eq!(chunk.usage.unwrap().completion_tokens, 2);
    }

    #[test]
    fn normal_content_chunk_has_no_usage() {
        let chunk: StreamChunk = serde_json::from_str(
            r#"{"choices":[{"delta":{"content":"Hallo"},"finish_reason":null}]}"#,
        )
        .unwrap();
        assert!(chunk.usage.is_none());
        assert_eq!(chunk.choices.len(), 1);
    }
}
