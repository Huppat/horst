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
    // Nur gegen den lokalen llama.cpp-Server sinnvoll: OpenRouter hat unter dieser
    // Basis-URL keinen Embedding-Endpunkt — der Aufruf würde nur ~2 s pro Task
    // verbrennen und nie einen Vektor liefern.
    if api_base.contains("openrouter.ai") {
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

#[cfg(test)]
mod tests {
    use super::cosine;

    #[test]
    fn identical_vectors_have_similarity_one() {
        let v = vec![0.5, -1.0, 2.0];
        assert!((cosine(&v, &v) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn orthogonal_vectors_have_similarity_zero() {
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
    }

    #[test]
    fn opposite_vectors_have_similarity_minus_one() {
        assert!((cosine(&[1.0, 2.0], &[-1.0, -2.0]) + 1.0).abs() < 1e-6);
    }

    #[test]
    fn mismatched_or_zero_vectors_yield_zero() {
        assert_eq!(cosine(&[1.0, 2.0], &[1.0]), 0.0);
        assert_eq!(cosine(&[], &[]), 0.0);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 2.0]), 0.0);
    }
}
