use anyhow::{anyhow, Result};
use reqwest::Client;
use serde_json::json;
use std::io::IsTerminal;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};
use tracing::info;

use crate::api::request_debug::RequestDebugLogger;
use crate::api::types::{
    FunctionCall, ModelResponse, StreamChunk, ToolCall, ToolDefinition, WireMessage,
};
use crate::net::NetworkPolicy;

/// Modelle, die komplett gesperrt sind — nie verwenden, auch nicht über Free-Accounts.
/// Sie sind unzuverlässig (429, leere Antworten, Disconnects) und verschleudern API-Guthaben.
const BLACKLISTED_MODELS: &[&str] = &[
    "google/gemma-4-31b-it:free",
    "google/gemini-4-26b-a4b-it:free",
    "qwen/qwen3-next-80b-a3b-instruct:free",
    "meta-llama/llama-3.3-70b-instruct:free",
    "qwen/qwen3-coder:free",
];

/// Prüft, ob ein Modellname auf der Blacklist steht.
fn is_blacklisted(model: &str) -> bool {
    BLACKLISTED_MODELS.iter().any(|b| model == *b)
}

pub struct LlmClient {
    client: Client,
    api_url: String,
    api_key: Option<String>,
    model: Option<String>,
    temperature: Option<f32>,
    top_p: f32,
    top_k: u32,
    network_policy: NetworkPolicy,
    request_debug: RequestDebugLogger,
}

impl LlmClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        api_url: String,
        api_key: Option<String>,
        model: Option<String>,
        temperature: Option<f32>,
        top_p: f32,
        top_k: u32,
        connect_timeout_secs: u64,
        network_policy: NetworkPolicy,
        workspace: &Path,
    ) -> Result<Self> {
        // Blacklist-Prüfung: verbotene Modelle sofort ablehnen.
        if let Some(ref m) = model {
            if is_blacklisted(m) {
                return Err(anyhow!(
                    "FEHLER: Modell '{}' ist gesperrt (unzuverlässig, ständige 429/leere Antworten). \
                     Wähle ein anderes Modell.",
                    m
                ));
            }
        }

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(connect_timeout_secs.max(1)))
            .build()?;

        Ok(Self {
            client,
            api_url,
            api_key,
            model,
            temperature,
            top_p,
            top_k,
            network_policy,
            request_debug: RequestDebugLogger::new(workspace),
        })
    }

    /// Eine vom Parser abgelehnte Modellantwort in eine eigene Debug-Datei schreiben
    /// (wird vom Runner am Reject-Punkt aufgerufen).
    pub fn dump_invalid_response(&self, response_debug: &str) {
        self.request_debug.write_invalid_response(response_debug);
    }

    pub async fn chat_with_tools(
        &self,
        messages: Vec<WireMessage>,
        tools: Vec<ToolDefinition>,
        thinking_line: Option<&str>,
        on_token: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<ModelResponse> {
        self.chat_with_tools_and_image(messages, tools, thinking_line, on_token, None)
            .await
    }

    /// Wie `chat_with_tools`, aber mit optionalem multimodalem Content-Block
    /// (`[{type:"text",...},{type:"image_url",...}]`), der NUR für diese eine
    /// abgehende Anfrage die zuletzt gesendete User-Message ersetzt — die
    /// übergebene `messages`-Liste (und damit die persistente Historie, aus der
    /// sie geklont wurde) bleibt unverändert Text. So sieht das lokale Modell
    /// ein per Chat angehängtes Bild direkt in der ersten Antwort, ohne dass der
    /// Gesprächsverlauf dauerhaft mit Base64-Bilddaten aufgebläht wird — das
    /// Bild muss dafür bei jeder folgenden Runde erneut übergeben werden.
    pub async fn chat_with_tools_and_image(
        &self,
        messages: Vec<WireMessage>,
        tools: Vec<ToolDefinition>,
        thinking_line: Option<&str>,
        on_token: Option<&(dyn Fn(&str) + Send + Sync)>,
        image_override: Option<serde_json::Value>,
    ) -> Result<ModelResponse> {
        self.network_policy.check(&self.api_url)?;

        let mut request = json!({
            "messages": messages,
            "top_p": self.top_p,
            "top_k": self.top_k,
            "tools": tools,
            "parallel_tool_calls": false,
            "stream": true,
            "stream_options": { "include_usage": true },
        });

        if let Some(content) = image_override {
            if let Some(last_user) = request["messages"]
                .as_array_mut()
                .and_then(|list| list.iter_mut().rev().find(|m| m["role"] == "user"))
            {
                last_user["content"] = content;
            }
        }

        request["chat_template_kwargs"] = json!({ "enable_thinking": false });
        // Reasoning-Modelle (v.a. über OpenRouter, z.B. openrouter/free) streamen ihren
        // Text sonst ins Feld delta.reasoning statt delta.content — Horst sähe nur
        // leere Antworten. WICHTIG: "exclude", nicht "enabled: false" — manche Modelle
        // antworten auf das Abschalten mit 400 "Reasoning is mandatory". exclude lässt
        // sie denken, hält das Denken aber aus der Antwort raus. llama.cpp ignoriert
        // das unbekannte Feld (alles live verifiziert 2026-07-02).
        request["reasoning"] = json!({ "exclude": true });

        // OpenRouter-spezifisch: Ausgabe-Budget deckeln — ohne max_tokens reserviert
        // OpenRouter das Modell-Maximum (z.B. 65k Tokens) vom Guthaben → 402 bei
        // kleinem Guthaben.
        //
        // BEWUSST KEIN provider.require_parameters mehr: das filtert Provider nach
        // ALLEN gesendeten Parametern — in Kombination mit "reasoning" ergab das für
        // Nicht-Reasoning-Modelle 404 "No endpoints found" (live-debuggt 2026-07-03).
        // Die Tool-Fähigkeit wird stattdessen an der Modell-Liste gesichert:
        // fetch_models zeigt nur noch Modelle mit "tools" in supported_parameters.
        if self.api_url.contains("openrouter.ai") {
            request["max_tokens"] = json!(8192);
        }

        // Temperatur nur senden, wenn gesetzt — sonst entscheidet der LLM-Server selbst.
        if let Some(temp) = self.temperature {
            request["temperature"] = json!(temp);
        }

        if let Some(model) = self.model.as_ref().filter(|value| !value.trim().is_empty()) {
            request["model"] = json!(model);
        }

        let started = Instant::now();
        // Bis zu 3 Wiederholungen bei transienten Verbindungsfehlern (Server startet
        // gerade neu, lädt das Modell, Verbindung abgerissen). Vorher killte ein
        // einziger Sekunden-Aussetzer des llama-servers den kompletten Task
        // ("connection closed before message completed", live 2026-07-04). Nur der
        // Sendeversuch wird wiederholt — es ist noch kein Token geflossen, der
        // Request ist also gefahrlos wiederholbar. Timeouts sind ausgenommen
        // (die dauern ohnehin lange und deuten nicht auf einen Neustart hin).
        const MAX_RETRIES: u32 = 3;
        let mut attempt: u32 = 0;
        let mut response = loop {
            let mut builder = self.client.post(&self.api_url).json(&request);
            if let Some(key) = self.api_key.as_ref().filter(|value| !value.is_empty()) {
                builder = builder.header("Authorization", format!("Bearer {key}"));
            }
            match builder.send().await {
                Ok(response) => break response,
                Err(error) => {
                    let transient =
                        (error.is_connect() || error.is_request()) && !error.is_timeout();
                    if transient && attempt < MAX_RETRIES {
                        attempt += 1;
                        tracing::warn!(
                            "LLM-Server kurz nicht erreichbar — Versuch {attempt}/{MAX_RETRIES} \
                            in {}s: {error}",
                            2 * attempt
                        );
                        tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64))
                            .await;
                        continue;
                    }
                    self.request_debug.write_transport_error(
                        &self.api_url,
                        &request,
                        started.elapsed(),
                        &error,
                    );
                    self.request_debug.log_round(
                        &request,
                        &json!({"error": "transport", "detail": error.to_string()}),
                    );
                    return Err(error.into());
                }
            }
        };

        let status = response.status();
        let status_code = status.as_u16();

        if !status.is_success() {
            let body_text = response.text().await.unwrap_or_default();
            self.request_debug.write_response_error(
                &self.api_url,
                &request,
                started.elapsed(),
                "http_status",
                Some(status_code),
                &format!("LLM request failed with status {status}"),
                Some(&body_text),
            );
            self.request_debug.log_round(
                &request,
                &json!({"error": "http_status", "status": status_code, "body": body_text}),
            );
            return Err(anyhow!(
                "LLM request failed with status {}: {}",
                status,
                body_text
            ));
        }

        // Streaming accumulation state
        let mut content_buf = String::new();
        // Rollierendes Fenster der letzten Zeichen für die Wiederholungserkennung unten —
        // bewusst getrennt von content_buf, damit der Check bei langen (legitimen)
        // Antworten O(Fenstergröße) statt O(ganze Antwort) pro Chunk bleibt.
        let mut repeat_window = String::new();
        // Echte Token-Zählung des Servers (kommt im letzten Chunk).
        let mut last_usage: Option<crate::api::types::UsageInfo> = None;
        // Nur Diagnose: wie viel Denk-Text kam, falls die Antwort sonst leer bleibt.
        let mut reasoning_chars: usize = 0;
        // tool_slots[index] = (id, name, accumulated_args)
        let mut tool_slots: Vec<(String, String, String)> = Vec::new();
        let mut finish_reason: Option<String> = None;
        let mut token_count: u32 = 0;
        let mut sse_buf = String::new();
        let mut raw_body = String::new();
        let tty = std::io::stderr().is_terminal();
        // Gedimmter Denk-Spruch (thinking.txt) vor dem animierten Spinner + Token-Zähler.
        const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let mut spin: usize = 0;
        let status_prefix = thinking_line
            .map(|s| format!("\x1b[2m💭 {s}\x1b[0m  "))
            .unwrap_or_default();
        if tty {
            eprint!("\r\x1b[K{status_prefix}{} 0 tokens...", SPINNER[0]);
            let _ = std::io::stderr().flush();
        }

        'stream: loop {
            let chunk = match response.chunk().await {
                Ok(Some(b)) => b,
                Ok(None) => break,
                Err(error) => {
                    if tty {
                        eprint!("\r\x1b[K");
                        let _ = std::io::stderr().flush();
                    }
                    self.request_debug.write_response_error(
                        &self.api_url,
                        &request,
                        started.elapsed(),
                        "read_stream_chunk",
                        Some(status_code),
                        &error.to_string(),
                        None,
                    );
                    self.request_debug.log_round(
                        &request,
                        &json!({"error": "read_stream_chunk", "detail": error.to_string()}),
                    );
                    return Err(anyhow!("SSE stream read error: {error}"));
                }
            };

            let text = String::from_utf8_lossy(&chunk);
            sse_buf.push_str(&text);
            raw_body.push_str(&text);

            // Process all complete SSE events (terminated by \n\n)
            while let Some(pos) = sse_buf.find("\n\n") {
                let event = sse_buf[..pos].to_string();
                sse_buf.drain(..pos + 2);

                for line in event.lines() {
                    let Some(json_str) = line.strip_prefix("data: ") else {
                        continue;
                    };
                    let json_str = json_str.trim();
                    if json_str == "[DONE]" {
                        continue;
                    }

                    let Ok(sc) = serde_json::from_str::<StreamChunk>(json_str) else {
                        continue;
                    };

                    if let Some(u) = sc.usage {
                        last_usage = Some(u);
                    }

                    for choice in sc.choices {
                        if let Some(fr) = choice.finish_reason {
                            if !fr.is_empty() {
                                finish_reason = Some(fr);
                            }
                        }
                        if let Some(text) = choice.delta.content {
                            if let Some(cb) = on_token {
                                cb(&text);
                            }
                            content_buf.push_str(&text);

                            // Wiederholungserkennung: bricht die Runde ab, wenn ein kurzer
                            // Textabschnitt (N-Gramm) innerhalb eines rollierenden Fensters
                            // mehrfach wortwörtlich wiederkehrt — Anzeichen einer
                            // festhängenden Generierung. Live beobachtet: eine einzelne
                            // Antwort lief 11.000+ Tokens lang in einer Wiederholungsschleife
                            // (variierender Satzbau, aber wiederkehrende Kernphrasen), ohne
                            // dass je ein finish_reason ankam (2026-07-12). N-Gramm-Zählung
                            // statt reinem Suffix-Vergleich, weil sich der Wortlaut zwischen
                            // Wiederholungen leicht unterscheiden kann (in Python gegen den
                            // echten Fall getestet). Bewusst KEIN reines Token-/Zeit-Limit,
                            // damit legitime lange Antworten (z.B. große Dateien) nicht
                            // abgeschnitten werden — repeat_window bleibt fensterbegrenzt,
                            // damit der Check bei solchen Antworten trotzdem O(1) bleibt.
                            const REPEAT_NGRAM_CHARS: usize = 20;
                            const REPEAT_WINDOW_CHARS: usize = 500;
                            const REPEAT_MIN_HITS: usize = 4;
                            repeat_window.push_str(&text);
                            let rw_len = repeat_window.chars().count();
                            if rw_len > REPEAT_WINDOW_CHARS {
                                let skip = rw_len - REPEAT_WINDOW_CHARS;
                                repeat_window = repeat_window.chars().skip(skip).collect();
                            }
                            if repeat_window.chars().count() >= REPEAT_WINDOW_CHARS {
                                let window_chars: Vec<char> = repeat_window.chars().collect();
                                let mut counts: std::collections::HashMap<&[char], usize> =
                                    std::collections::HashMap::new();
                                let mut loop_hit = false;
                                for start in 0..=(window_chars.len() - REPEAT_NGRAM_CHARS) {
                                    let gram = &window_chars[start..start + REPEAT_NGRAM_CHARS];
                                    let c = counts.entry(gram).or_insert(0);
                                    *c += 1;
                                    if *c >= REPEAT_MIN_HITS {
                                        loop_hit = true;
                                        break;
                                    }
                                }
                                if loop_hit {
                                    tracing::warn!(
                                        "LLM-Antwort in Wiederholungsschleife erkannt — Stream \
                                        nach {token_count} Tokens abgebrochen"
                                    );
                                    finish_reason = Some("loop_detected".to_string());
                                    break 'stream;
                                }
                            }
                        }
                        if let Some(r) = choice.delta.reasoning {
                            reasoning_chars += r.chars().count();
                        }
                        if let Some(tc_deltas) = choice.delta.tool_calls {
                            for tc in tc_deltas {
                                while tool_slots.len() <= tc.index {
                                    tool_slots.push((String::new(), String::new(), String::new()));
                                }
                                if let Some(id) = tc.id {
                                    if !id.is_empty() {
                                        tool_slots[tc.index].0 = id;
                                    }
                                }
                                if let Some(func) = tc.function {
                                    if let Some(name) = func.name {
                                        tool_slots[tc.index].1.push_str(&name);
                                    }
                                    if let Some(args) = func.arguments {
                                        tool_slots[tc.index].2.push_str(&args);
                                    }
                                }
                            }
                        }
                    }

                    token_count += 1;
                    if tty && token_count % 8 == 0 {
                        let frame = SPINNER[spin % SPINNER.len()];
                        spin += 1;
                        eprint!("\r\x1b[K{status_prefix}{frame} {} tokens...", token_count);
                        let _ = std::io::stderr().flush();
                    }
                }
            }
        }

        // Clear counter line
        if tty {
            eprint!("\r\x1b[K");
            let _ = std::io::stderr().flush();
        }

        // Assemble ToolCalls from accumulated slots
        let tool_calls: Vec<ToolCall> = tool_slots
            .into_iter()
            .filter(|(_, name, _)| !name.is_empty())
            .map(|(id, name, args)| {
                let parsed = serde_json::from_str(&args)
                    .unwrap_or(serde_json::Value::Object(Default::default()));
                // Kanonisieren: manche Modelle liefern die Argumente doppelt
                // JSON-kodiert (als String) oder null — beides reparieren, sonst
                // findet die Validierung keine Felder und der Aufruf scheitert.
                let arguments = match parsed {
                    serde_json::Value::String(s) => serde_json::from_str(&s)
                        .unwrap_or(serde_json::Value::Object(Default::default())),
                    serde_json::Value::Null => serde_json::Value::Object(Default::default()),
                    other => other,
                };
                ToolCall {
                    id,
                    kind: "function".to_string(),
                    function: FunctionCall { name, arguments },
                }
            })
            .collect();

        // Debug: Tool-Calls vom LLM loggen (für Live-Monitoring über IPC)
        if !tool_calls.is_empty() {
            for tc in &tool_calls {
                info!(
                    "LLM tool_call: id={} function={} arguments={}",
                    tc.id, tc.function.name, tc.function.arguments
                );
            }
        }

        // Rettungsanker: Tool-Call als roher Text (<tool_call>…</tool_call>) statt über
        // die API-Struktur — typisch für lokales Qwen. Herausfischen und als echten
        // Tool-Call behandeln, der Tag-Müll verschwindet aus dem Antworttext.
        let mut content_buf = content_buf;
        let mut tool_calls = tool_calls;
        if tool_calls.is_empty() && content_buf.contains("tool_call>") {
            if let Some((cleaned, call)) =
                crate::api::native_tool::extract_native_tool_call(&content_buf)
            {
                tracing::info!(
                    "Nativer <tool_call> im Antworttext erkannt und übernommen: {}",
                    call.function.name
                );
                content_buf = cleaned;
                tool_calls.push(call);
            }
        }

        // Diagnose-Netz: Antwort leer, aber das Modell hat gedacht → das Modell hat seinen
        // Text ins Reasoning-Feld gesteckt (sollte durch "reasoning: enabled=false" im
        // Request nicht mehr passieren — falls doch, hier sichtbar machen).
        let mut dialect_warning = None;
        if content_buf.is_empty() && tool_calls.is_empty() && reasoning_chars > 0 {
            let detail = format!(
                "Modellantwort ohne Text/Tool-Calls, aber mit {reasoning_chars} Zeichen \
                Reasoning — Modell ignoriert die Reasoning-Abschaltung"
            );
            tracing::warn!("{detail}");
            dialect_warning = Some(detail);
        }

        let content = if content_buf.is_empty() {
            None
        } else {
            Some(content_buf)
        };

        self.request_debug.log_round(
            &request,
            &json!({
                "content": content,
                "tool_calls": tool_calls,
                "finish_reason": finish_reason,
                "completion_tokens": last_usage.as_ref().map(|u| u.completion_tokens),
                "dialect_warning": dialect_warning,
                "elapsed_ms": started.elapsed().as_millis(),
            }),
        );

        Ok(ModelResponse {
            content,
            tool_calls,
            finish_reason,
            usage: last_usage,
            dialect_warning,
        })
    }
}

