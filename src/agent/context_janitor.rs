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
    // Leere Messages entfernen — LLMs lehnen Messages ohne Content und ohne Tool-Calls ab.
    let messages: Vec<WireMessage> = messages
        .into_iter()
        .filter(|m| {
            let has_content = m.content.as_deref().map_or(false, |c| !c.trim().is_empty());
            let has_tool_calls = m.tool_calls.as_ref().map_or(false, |tcs| !tcs.is_empty());
            has_content || has_tool_calls
        })
        .collect();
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
