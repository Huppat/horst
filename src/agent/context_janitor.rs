//! Deterministischer Kontext-Aufräumer ("Janitor").
//!
//! Läuft vor jeder Modell-Anfrage auf einer KOPIE des Verlaufs (siehe
//! `history::request_messages`). Der gespeicherte Verlauf bleibt unverändert.
//!
//! **Cache-bewusst:** Die Entscheidung hängt nur vom Inhalt EINER Nachricht (bzw. vom
//! Vergleich mit früheren Inhalten) ab, nie vom neuesten Stand des Verlaufs — deshalb ist
//! das Ergebnis pro Position stabil und der Präfix bleibt von Runde zu Runde gleich.
//!
//! Angepasst von einem älteren Projekt (`/home/hubi/projekte/lasttry`): dort erwartete die
//! Dedup-Regel Tool-Ergebnisse als JSON mit `tool_name`/`requested_path`/`content`-Feldern.
//! Horsts Werkzeuge liefern rohen Text ohne diese Hülle — die Dedup-Regel arbeitet hier
//! stattdessen rein über einen Inhalts-Hash, unabhängig von Werkzeugname oder Pfad.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use crate::api::types::WireMessage;

/// Ab dieser Länge gilt ein zusammenhängender Base64-Lauf als Blob (Screenshot/Bild).
const BASE64_RUN_THRESHOLD: usize = 4000;

/// Ab dieser Länge lohnt sich das Dedup eines wiederholten identischen Tool-Ergebnisses
/// (cache-Bust nur für große Ersparnis).
const DEDUP_MIN_BODY_CHARS: usize = 4000;

pub fn prune_context(messages: Vec<WireMessage>) -> Vec<WireMessage> {
    dedupe_identical_large_results(elide_binary_blobs(messages))
}

/// Regel A: Tool-Ergebnisse mit großem Base64-Blob (z.B. ein Screenshot) durch eine Notiz
/// ersetzen. Als Text ohnehin nutzlos; echtes Bild-Sehen läuft über view_image.
fn elide_binary_blobs(messages: Vec<WireMessage>) -> Vec<WireMessage> {
    messages
        .into_iter()
        .enumerate()
        .map(|(index, mut message)| {
            if index > 0 && message.role == "tool" {
                if let Some(content) = message.content.as_deref() {
                    if longest_base64_run(content) >= BASE64_RUN_THRESHOLD {
                        message.content = Some(elided_note(content.len()));
                    }
                }
            }
            message
        })
        .collect()
}

/// Regel B: Kommt derselbe große Tool-Ergebnis-Inhalt mehrfach vor (z.B. dieselbe Datei
/// zweimal unverändert gelesen), bleibt nur die ERSTE Kopie stehen; spätere identische
/// Wiederholungen werden durch eine kurze Notiz ersetzt (der Inhalt steht ja unverändert
/// weiter oben im Verlauf). Nur ab `DEDUP_MIN_BODY_CHARS`, damit der Cache nur dort bricht,
/// wo die Ersparnis groß ist. Ändert sich der Inhalt (z.B. nach einer Bearbeitung), ist der
/// Hash anders → kein Dedup, der neue Stand bleibt sichtbar.
fn dedupe_identical_large_results(messages: Vec<WireMessage>) -> Vec<WireMessage> {
    let mut seen: HashSet<u64> = HashSet::new();
    messages
        .into_iter()
        .enumerate()
        .map(|(index, mut message)| {
            if index > 0 && message.role == "tool" {
                if let Some(content) = message.content.as_deref() {
                    if content.chars().count() >= DEDUP_MIN_BODY_CHARS {
                        let key = stable_hash(content);
                        // insert() == false → identischer Inhalt kam schon früher vor.
                        if !seen.insert(key) {
                            message.content = Some(dedup_note(content.len()));
                        }
                    }
                }
            }
            message
        })
        .collect()
}

fn stable_hash(content: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

fn dedup_note(bytes: usize) -> String {
    format!(
        "[gekürzt: identischer Werkzeug-Ergebnis-Inhalt wurde bereits weiter oben im Verlauf \
        gezeigt und unverändert übernommen, {bytes} Zeichen]"
    )
}

fn longest_base64_run(s: &str) -> usize {
    let mut max = 0usize;
    let mut cur = 0usize;
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=' {
            cur += 1;
            if cur > max {
                max = cur;
            }
        } else {
            cur = 0;
        }
    }
    max
}

fn elided_note(bytes: usize) -> String {
    format!("[gekürzt: großer Binär-/Bild-Inhalt aus dem Kontext entfernt, {bytes} Zeichen]")
}

#[cfg(test)]
mod tests {
    use super::prune_context;
    use crate::api::types::WireMessage;

    fn tool(id: &str, name: &str, body: &str) -> WireMessage {
        WireMessage::tool_result(id, name, body.to_string())
    }

    #[test]
    fn elides_large_base64_blob() {
        let blob = "A".repeat(5000);
        let messages = vec![
            WireMessage::text("system", "rolle".to_string()),
            tool("c1", "view_image", &blob),
        ];
        let out = prune_context(messages);
        let content = out[1].content.as_deref().unwrap();
        assert!(content.contains("gekürzt"), "Blob sollte elidiert sein: {content}");
    }

    #[test]
    fn keeps_small_results_and_system_prompt() {
        let messages = vec![
            WireMessage::text("system", "rolle bleibt".to_string()),
            tool("c1", "read_file", "kurzer Inhalt"),
        ];
        let out = prune_context(messages);
        assert_eq!(out[0].content.as_deref(), Some("rolle bleibt"));
        assert_eq!(out[1].content.as_deref(), Some("kurzer Inhalt"));
    }

    #[test]
    fn dedupes_later_identical_large_result_keeps_first() {
        let big = "carData ".repeat(800); // > DEDUP_MIN_BODY_CHARS, kein Base64-Lauf
        let messages = vec![
            WireMessage::text("system", "rolle".to_string()),
            tool("c1", "read_file", &big), // erster Read → bleibt
            WireMessage::text("assistant", "denke".to_string()),
            tool("c2", "read_file", &big), // identischer Re-Read → elidiert
        ];
        let out = prune_context(messages);
        assert_eq!(out[1].content.as_deref(), Some(big.as_str()));
        let later = out[3].content.as_deref().unwrap();
        assert!(later.contains("gekürzt"), "späterer Re-Read sollte elidiert sein: {later}");
        assert!(!later.contains(&big));
    }

    #[test]
    fn does_not_dedupe_small_identical_results() {
        let small = "y".repeat(100); // < DEDUP_MIN_BODY_CHARS
        let messages = vec![
            WireMessage::text("system", "rolle".to_string()),
            tool("c1", "read_file", &small),
            tool("c2", "read_file", &small),
        ];
        let out = prune_context(messages);
        assert_eq!(out[1].content.as_deref(), Some(small.as_str()));
        assert_eq!(out[2].content.as_deref(), Some(small.as_str()), "kleine Reads bleiben beide");
    }

    #[test]
    fn does_not_dedupe_different_bodies() {
        let a = "alpha ".repeat(1000);
        let b = "bravo ".repeat(1000);
        let messages = vec![
            WireMessage::text("system", "rolle".to_string()),
            tool("c1", "read_file", &a),
            tool("c2", "read_file", &b), // gleicher Name, anderer Inhalt (z.B. nach Edit)
        ];
        let out = prune_context(messages);
        assert_eq!(out[1].content.as_deref(), Some(a.as_str()));
        assert_eq!(out[2].content.as_deref(), Some(b.as_str()), "geänderter Re-Read bleibt");
    }
}
