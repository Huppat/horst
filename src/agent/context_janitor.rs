//! Deterministischer Kontext-Aufräumer ("Janitor").
//!
//! Läuft vor jeder Modell-Anfrage auf einer KOPIE des Verlaufs (siehe
//! `history::request_messages`). Der gespeicherte Verlauf bleibt unverändert.
//!
//! **Cache-bewusst:** Keine Regel schreibt etwas um, was eine frühere Runde schon
//! umgeschrieben hat, und die beiden Fenstersregeln (C und D) rücken pro Runde genau eine
//! Position — ganz dicht vors Ende des Verlaufs. Der lange Vordergrund des Prompts bleibt
//! damit byte-weise identisch.
//!
//! Gemessen am 16.12.2026: bei 240.000 Prompt-Tokens meldete die Engine `cached_tokens 0`
//! und brauchte 145 s nur fürs Lesen des Prompts; bei 8.000 Tokens waren 7.211 davon
//! gecacht. An dieser Engine liegt die Grenze also an der **Größe**, nicht an der
//! Reihenfolge — was die Fenstersregeln stabil machen, nützt erst, wenn der Prompt klein
//! genug ist, dass der Präfix überhaupt im Speicher bleibt. Deshalb Regel D.
//!
//! Angepasst von einem älteren Projekt: dort erwartete die
//! Dedup-Regel Tool-Ergebnisse als JSON mit `tool_name`/`requested_path`/`content`-Feldern.
//! Horsts Werkzeuge liefern rohen Text ohne diese Hülle — die Dedup-Regel arbeitet hier
//! stattdessen rein über einen Inhalts-Hash, unabhängig von Werkzeugname oder Pfad.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use serde_json::{json, Value};

use crate::api::types::WireMessage;

/// Feld, das ein schon entkleidetes Argument kennzeichnet. Es hält die Regel D idempotent:
/// ein entkleidetes Argument wird in keiner späteren Runde nochmal umgeschrieben.
const GEKUERZT_MARKE: &str = "_gekuerzt";

/// Ab dieser Länge gilt ein zusammenhängender Base64-Lauf als Blob (Screenshot/Bild).
const BASE64_RUN_THRESHOLD: usize = 4000;

/// Ab dieser Länge lohnt sich das Dedup eines wiederholten identischen Tool-Ergebnisses
/// (cache-Bust nur für große Ersparnis).
const DEDUP_MIN_BODY_CHARS: usize = 4000;

/// Regel C: wie viele Werkzeug-Ergebnisse zuletzt **voll** mitgehen. Alles ältere geht nur
/// noch als Rumpf (Anfang + Ende) in die Anfrage.
///
/// Gemessen am 16.12.2026 in der Aufgabe pagoda/test: 115 Werkzeug-Ergebnisse, rund
/// 390.000 Zeichen pro Anfrage (163.000 Prompt-Tokens). Elf kurze Nutzersätze — darunter
/// „Komm, lass gut sein." und drei ausdrückliche Einsprüche — standen gegen diese Masse
/// an eigenem Datei-Rohstoff, und das Modell verlor darin die Reihenfolge der Aufgabe.
const VOLLE_WERKZEUG_ERGEBNISSE: usize = 12;

/// Wie viele Zeichen vom Anfang und vom Ende eines älteren Ergebnisses bleiben.
const WERKZEUG_RUMPF_ZEICHEN: usize = 400;

/// Regel D: wie viele Werkzeug-**aufrufe** zuletzt voll mitgehen. Ein `write_file` oder
/// `append` übergibt eine ganze Datei als Argument — dieser Rumpf blieb bisher für immer
/// im Kontext stehen, weil alle bisherigen Regeln nur `tool`-Ergebnisse anfassen.
///
/// Gemessen am 16.12.2026 um 20:45 Uhr in derselben Aufgabe (244.378 Prompt-Tokens):
/// 509.780 der 648.580 Zeichen waren assistant-Nachrichten, davon 481.667 Zeichen
/// Argumente eigener Werkzeug-Aufrufe — 99 % davon in Aufrufen, die älter waren als die
/// neuesten 12. Größter Einzelblock 26.854 Zeichen. Die Ergebnisse waren zu diesem
/// Zeitpunkt schon auf 94.788 Zeichen gestutzt; die Aufrufe waren die ganze Last.
const VOLLE_WERKZEUG_AUFRUFE: usize = 12;

/// Ab dieser Länge lohnt es, die Argumente eines älteren Aufrufs zu entkleiden. Kürzere
/// Argumente (eine Zeile Shell, ein Pfad) bleiben stehen — sie kosten nichts, und ihr
/// Wortlaut ist oft genau die Stelle, an der etwas schiefging.
const AUFRUF_ARGUMENT_ZEICHEN: usize = 600;

/// Wie viel vom Argument-Text als Anfang und als Ende erhalten bleibt.
const AUFRUF_ABRISS_ZEICHEN: usize = 200;

pub fn prune_context(messages: Vec<WireMessage>) -> Vec<WireMessage> {
    // Leere Messages entfernen — LLMs lehnen Messages ohne Content und ohne Tool-Calls ab.
    // AUSNAHME tool-Ergebnisse: die dürfen nie verschwinden, sonst bleibt der zugehörige
    // assistant-Tool-Call unbeantwortet und der Provider lehnt die Anfrage mit 400 ab
    // (real passiert bei read_file auf eine 0-Byte-Datei). Leerer Inhalt wird stattdessen
    // durch eine Notiz ersetzt.
    let messages: Vec<WireMessage> = messages
        .into_iter()
        .filter_map(|mut m| {
            let has_content = m.content.as_deref().map_or(false, |c| !c.trim().is_empty());
            let has_tool_calls = m.tool_calls.as_ref().map_or(false, |tcs| !tcs.is_empty());
            if has_content || has_tool_calls {
                return Some(m);
            }
            if m.role == "tool" {
                m.content = Some("[leeres Werkzeug-Ergebnis: die Ausgabe war leer, z.B. eine leere Datei]".to_string());
                return Some(m);
            }
            None
        })
        .collect();
    elide_older_tool_call_bodies(elide_older_tool_results(dedupe_identical_large_results(elide_binary_blobs(messages))))
}

/// Regel C: ältere Werkzeug-Ergebnisse nur als Rumpf mitschicken.
///
/// Bewusst **positionell** und nicht über ein Zeichenbudget: ein Ergebnis wird gekürzt,
/// sobald es nicht mehr zu den letzten `VOLLE_WERKZEUG_ERGEBNISSE` gehört. Damit pro Runde
/// genau EIN Ergebnis neu gekürzt wird — und das ganz hinten im Verlauf. Der Anfang des
/// Präfix bleibt identisch, der Prompt-Cache reißt nicht (die Engine cacht hier regelmäßig
/// über 150.000 Tokens desselben Vordergrunds).
fn elide_older_tool_results(mut messages: Vec<WireMessage>) -> Vec<WireMessage> {
    let positionen: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == "tool")
        .map(|(index, _)| index)
        .collect();

    if positionen.len() <= VOLLE_WERKZEUG_ERGEBNISSE {
        return messages;
    }
    let alter = positionen.len() - VOLLE_WERKZEUG_ERGEBNISSE;

    for &index in positionen.iter().take(alter) {
        let Some(inhalt) = messages[index].content.as_deref() else {
            continue;
        };
        let zeichen: Vec<char> = inhalt.chars().collect();
        // Kleine Ergebnisse lohnen nicht — und ein schon gekürztes bleibt, wie es ist.
        if zeichen.len() <= WERKZEUG_RUMPF_ZEICHEN * 3 {
            continue;
        }
        let kopf: String = zeichen[..WERKZEUG_RUMPF_ZEICHEN].iter().collect();
        let schwanz: String = zeichen[zeichen.len() - WERKZEUG_RUMPF_ZEICHEN..]
            .iter()
            .collect();
        messages[index].content = Some(format!(
            "{kopf}\n[älteres Werkzeug-Ergebnis: {} Zeichen übersprungen — Anfang und Ende \
            stehen da, das Ganze liegt nicht mehr im Kontext]\n{schwanz}",
            zeichen.len() - 2 * WERKZEUG_RUMPF_ZEICHEN
        ));
    }
    messages
}

/// Regel D: die Datei-Rümpfe älterer Werkzeug-**Aufrufe** entkleiden.
///
/// Wieder positionell, genau wie Regel C: pro Runde rutscht genau EIN Aufruf aus dem
/// Voll-Fenster, und zwar dicht vors Ende des Verlaufs. Was einmal entkleidet ist, bleibt
/// es — die Ersatz-Argumente tragen ihr Kennzeichenfeld und werden nie nochmal angefasst.
/// Ohne diese Bedingung würden die erhaltenen Abrisse jede Runde ein Stück kleiner und der
/// Präfix-Cache der Engine ginge mitten im Verlauf ein zweites Mal verloren.
///
/// Was bleibt: der Werkzeugname (steht ohnehin am Aufruf), die Zielfelder (Pfad, Befehl,
/// Muster …) und je ein Abriß von Anfang und Ende. Der Inhalt selbst liegt auf der Platte —
/// `read_file` holt ihn zurück.
fn elide_older_tool_call_bodies(mut messages: Vec<WireMessage>) -> Vec<WireMessage> {
    let positionen: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| {
            message
                .tool_calls
                .as_ref()
                .map_or(false, |calls| !calls.is_empty())
        })
        .map(|(index, _)| index)
        .collect();

    if positionen.len() <= VOLLE_WERKZEUG_AUFRUFE {
        return messages;
    }
    let alter = positionen.len() - VOLLE_WERKZEUG_AUFRUFE;

    for &index in positionen.iter().take(alter) {
        let Some(calls) = messages[index].tool_calls.as_mut() else {
            continue;
        };
        for call in calls.iter_mut() {
            if call.function.arguments.get(GEKUERZT_MARKE).is_some() {
                continue;
            }
            let text = call.function.arguments.to_string();
            if text.chars().count() <= AUFRUF_ARGUMENT_ZEICHEN {
                continue;
            }
            call.function.arguments =
                gekuerztes_argument(&call.function.name, &call.function.arguments, &text);
        }
    }
    messages
}

/// Die Ersatz-Argumente für einen entkleideten Aufruf — ein gültiges JSON-Objekt, denn der
/// Server will an dieser Stelle ein Argumentenobjekt (bzw. dessen Stringform) und keinen
/// Freitext.
fn gekuerztes_argument(name: &str, original: &Value, text: &str) -> Value {
    let zeichen: Vec<char> = text.chars().collect();
    let anfang: String = zeichen[..AUFRUF_ABRISS_ZEICHEN.min(zeichen.len())].iter().collect();
    let ende: String = if zeichen.len() > AUFRUF_ABRISS_ZEICHEN {
        zeichen[zeichen.len() - AUFRUF_ABRISS_ZEICHEN..].iter().collect()
    } else {
        String::new()
    };

    let mut ersatz = serde_json::Map::new();
    ersatz.insert(GEKUERZT_MARKE.to_string(), json!(true));
    ersatz.insert("werkzeug".to_string(), json!(name));
    // Woran der Aufruf sich zeigte, bleibt stehen — sonst weiß das Modell nicht mehr,
    // welche Datei es vor hundert Runden geschrieben hat.
    for schlussel in [
        "path", "file_path", "file", "target", "command", "pattern", "url", "question",
    ] {
        if let Some(wert) = original.get(schlussel) {
            if wert.to_string().chars().count() <= 300 {
                ersatz.insert(schlussel.to_string(), wert.clone());
            }
        }
    }
    ersatz.insert("anfang".to_string(), json!(anfang));
    ersatz.insert("ende".to_string(), json!(ende));
    ersatz.insert(
        "hinweis".to_string(),
        json!(format!(
            "Älterer Werkzeug-Aufruf: der übergebene Inhalt ({} Zeichen) steht nicht mehr im \
             Kontext. Die Datei liegt unverändert auf der Platte — mit read_file ist sie wieder da.",
            zeichen.len()
        )),
    );
    Value::Object(ersatz)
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
