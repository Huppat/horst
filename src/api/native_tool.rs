//! Nativer Qwen-Tool-Call-Rettungsanker .
//!
//! Lokale Modelle (v.a. Qwen) geben Tool-Aufrufe manchmal nicht über die API-Struktur
//! aus, sondern als rohen Text: `<tool_call>{"name":…,"arguments":…}</tool_call>`.
//! Ohne dieses Parsing sieht der Runner "nur Text", stupst an, das Modell wiederholt —
//! die klassische Schleife. Hier wird der Aufruf herausgefischt und wie ein normaler
//! Tool-Call behandelt; der Tag-Müll verschwindet aus dem Antworttext.

use serde::Deserialize;
use serde_json::Value;

use crate::api::types::{FunctionCall, ToolCall};

#[derive(Debug, Deserialize)]
struct NativeToolCall {
    #[serde(alias = "tool")]
    name: String,
    #[serde(default)]
    arguments: Value,
}

/// Sucht den ERSTEN `<tool_call>…</tool_call>`-Block im Text. Bei Erfolg:
/// (Text ohne den Block, der daraus gebaute ToolCall). Sonst None — auch bei
/// kaputtem JSON (dann soll der Text normal als Antwort durchlaufen, der
/// Wiederholungs-Schutz fängt Endlosversuche ab).
pub fn extract_native_tool_call(content: &str) -> Option<(String, ToolCall)> {
    let lower = content.to_lowercase();
    let open_start = lower.find("<tool_call>")?;
    let payload_start = open_start + "<tool_call>".len();
    let close_relative = lower[payload_start..].find("</tool_call>")?;
    let payload = &content[payload_start..payload_start + close_relative];
    let block_end = payload_start + close_relative + "</tool_call>".len();

    let native: NativeToolCall = serde_json::from_str(payload.trim()).ok()?;
    if native.name.trim().is_empty() {
        return None;
    }

    // Argumente normalisieren: Objekt bleibt, JSON-String wird geparst, Rest → {}.
    let arguments = match native.arguments {
        Value::Object(map) => Value::Object(map),
        Value::String(s) => serde_json::from_str(&s).unwrap_or(Value::Object(Default::default())),
        Value::Null => Value::Object(Default::default()),
        other => other,
    };

    let cleaned = format!("{}{}", &content[..open_start], &content[block_end..])
        .trim()
        .to_string();

    let id = format!(
        "native-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );

    Some((
        cleaned,
        ToolCall {
            id,
            kind: "function".to_string(),
            function: FunctionCall {
                name: native.name.trim().to_string(),
                arguments,
            },
        },
    ))
}
