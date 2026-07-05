//! Text-Embeddings über den llama.cpp-Server (OpenAI-kompatibler /v1/embeddings-Endpunkt).
//!
//! Grundlage für das semantische Langzeit-Gedächtnis: statt Wort-für-Wort-Vergleich
//! werden Bedeutungsvektoren verglichen ("printer" findet den "Drucker"-Eintrag).
//! Der Server muss dafür mit `--embeddings` gestartet sein — wenn nicht, liefert
//! `embed` still `None` und der Stichwort-Abruf bleibt der einzige Weg.

use tracing::debug;

/// Zeichen-Obergrenze pro Embedding-Anfrage (längere Texte bringen für den
/// Ähnlichkeitsvergleich nichts mehr und kosten nur Zeit).
const EMBED_MAX_CHARS: usize = 1000;
const TIMEOUT_SECS: u64 = 8;

/// Holt den Embedding-Vektor für einen Text. `None` bei jedem Fehler (Server ohne
/// --embeddings, Timeout, OpenRouter-Modus) — der Aufrufer degradiert dann auf
/// Stichwort-Suche, nie ein Fehler für den Nutzer.
pub async fn embed(api_base: &str, text: &str) -> Option<Vec<f32>> {
    // Nur gegen den lokalen llama.cpp-Server sinnvoll: OpenRouter und Groq haben unter
    // dieser Basis-URL keinen Embedding-Endpunkt für die Chat-Modelle — der Aufruf würde
    // nur ~2 s pro Task verbrennen und nie einen Vektor liefern.
    if api_base.contains("openrouter.ai") || api_base.contains("api.groq.com") {
        return None;
    }
    let text: String = text.trim().chars().take(EMBED_MAX_CHARS).collect();
    if text.is_empty() {
        return None;
    }

    let url = format!("{}/v1/embeddings", api_base.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(TIMEOUT_SECS))
        .build()
        .ok()?;

    let resp = client
        .post(&url)
        .json(&serde_json::json!({ "input": text }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        debug!("Embedding-Endpunkt nicht verfügbar (HTTP {})", resp.status());
        return None;
    }

    let json: serde_json::Value = resp.json().await.ok()?;
    let vector: Vec<f32> = json
        .get("data")?
        .get(0)?
        .get("embedding")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_f64().map(|f| f as f32))
        .collect();

    if vector.is_empty() { None } else { Some(vector) }
}

/// Kosinus-Ähnlichkeit zweier Vektoren (0 bei Längen-Mismatch oder Null-Vektoren).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut norm_a, mut norm_b) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    if norm_a == 0.0 || norm_b == 0.0 {
        return 0.0;
    }
    dot / (norm_a.sqrt() * norm_b.sqrt())
}
