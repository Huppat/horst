//! Validiert Werkzeug-Aufrufe VOR der Ausführung.
//!
//! Fehlt ein Pflichtfeld oder ist es leer, wird der Aufruf gar nicht erst ausgeführt und
//! landet nicht als scheinbar normales Tool-Ergebnis in der Historie — der Fehler geht
//! stattdessen direkt in die Schleifen-Erkennung (siehe `mod.rs`). Baut außerdem einen
//! kanonischen, von den rohen Argumenten unabhängigen Fingerabdruck für die
//! Wiederholungs-Erkennung.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use serde_json::Value;

/// Ergebnis einer erfolgreichen Vorab-Prüfung.
pub struct Validated {
    /// Kanonischer Fingerabdruck: Tool-Name + normalisierte Argumente. Lange Textwerte sind
    /// gehasht, damit der Fingerabdruck klein bleibt (einheitlich für alle Felder, nicht nur
    /// einzelne Tools).
    pub fingerprint: String,
}

/// Pflichtfelder je Werkzeug (Zeichenketten-Felder, die nicht leer sein dürfen). `None` heißt:
/// unbekanntes Werkzeug. Muss mit `tools::tool_definitions()` übereinstimmen — dafür gibt es
/// einen Exhaustivitätstest weiter unten.
fn required_string_fields(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "run_shell" => &["command", "reason"],
        "read_file" => &["path"],
        "write_file" => &["path", "content"],
        "list_dir" => &["path"],
        "notify" => &["title", "message"],
        "web_search" => &["query"],
        "read_url" => &["url"],
        "download_image" => &["source", "output_path"],
        "search_files" => &["query"],
        "search_in_files" => &["query"],
        "edit_file" => &["path", "old", "new"],
        "view_image" => &["source"],
        "list_background" => &[],
        "stop_background" => &[], // "id" ist eine Zahl, siehe unten
        "dbus_call" => &["service", "object_path", "interface", "method"],
        "dbus_introspect" => &["service", "object_path"],
        "frage_nutzer" => &["frage"],
        "setze_plan" => &[], // "schritte" ist ein Array, siehe unten
        "merke_dir" => &["titel", "inhalt"],
        "erinnere_dich" => &["thema"],
        "lies_anleitung" => &["name"],
        "lies_fenster" => &[],
        "klicke_element" => &[], // "nummer" ist eine Zahl, siehe unten
        "schreibe_in_feld" => &["text"], // "nummer" ist eine Zahl, siehe unten
        _ => return None,
    })
}

/// Prüft die Pflichtfelder eines Werkzeug-Aufrufs, bevor er ausgeführt wird.
pub fn validate_tool_call(name: &str, args: &Value) -> Result<Validated, String> {
    let Some(required) = required_string_fields(name) else {
        return Err(format!("FEHLER: Unbekanntes Werkzeug '{name}'"));
    };

    for field in required {
        let ok = args
            .get(*field)
            .and_then(Value::as_str)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !ok {
            return Err(format!(
                "FEHLER: '{name}' braucht ein nicht-leeres Feld '{field}', das fehlt oder ist leer."
            ));
        }
    }

    // stop_background hat ein zahlenwertiges Pflichtfeld statt eines Strings — dieselbe
    // Prüfung (as_u64), die execute_stop_background zum Auslesen verwendet.
    if name == "stop_background" && args.get("id").and_then(Value::as_u64).is_none() {
        return Err("FEHLER: 'stop_background' braucht eine ganze Zahl 'id'.".to_string());
    }

    // klicke_element/schreibe_in_feld brauchen eine ganze Zahl 'nummer'.
    if (name == "klicke_element" || name == "schreibe_in_feld")
        && args.get("nummer").and_then(Value::as_u64).is_none()
    {
        return Err(format!("FEHLER: '{name}' braucht eine ganze Zahl 'nummer'."));
    }

    // setze_plan braucht eine Liste 'schritte' mit mindestens einem nicht-leeren Eintrag.
    if name == "setze_plan" {
        let has_step = args
            .get("schritte")
            .and_then(Value::as_array)
            .map(|a| a.iter().any(|v| v.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)))
            .unwrap_or(false);
        if !has_step {
            return Err(
                "FEHLER: 'setze_plan' braucht eine Liste 'schritte' mit mindestens einem \
                nicht-leeren Schritt."
                    .to_string(),
            );
        }
    }

    Ok(Validated {
        fingerprint: format!("{name}::{}", normalize_for_fingerprint(args)),
    })
}

/// Ersetzt lange String-Werte durch einen kurzen Hash, damit der Fingerabdruck klein und
/// billig vergleichbar bleibt — einheitlich für jedes Feld jedes Werkzeugs (im Gegensatz zum
/// uneinheitlichen Ansatz in einem früheren Ansatz, wo nur zwei von vielen Tools ihre großen
/// Felder hashten und der Rest sie roh einbettete).
fn normalize_for_fingerprint(value: &Value) -> Value {
    const MAX_INLINE: usize = 200;
    match value {
        Value::String(s) if s.len() > MAX_INLINE => Value::String(format!("#{:016x}", stable_hash(s))),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                out.insert(k.clone(), normalize_for_fingerprint(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(normalize_for_fingerprint).collect()),
        other => other.clone(),
    }
}

fn stable_hash(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tools;
    use serde_json::json;

    #[test]
    fn every_defined_tool_has_a_validation_rule() {
        for def in tools::tool_definitions() {
            assert!(
                required_string_fields(&def.function.name).is_some(),
                "Werkzeug '{}' aus tool_definitions() hat keine Validierungsregel in validate.rs",
                def.function.name
            );
        }
    }

    #[test]
    fn rejects_missing_or_empty_required_fields() {
        assert!(validate_tool_call("run_shell", &json!({})).is_err());
        assert!(validate_tool_call("run_shell", &json!({"command": "", "reason": "x"})).is_err());
        assert!(validate_tool_call("run_shell", &json!({"command": "  ", "reason": "x"})).is_err());
        assert!(validate_tool_call("write_file", &json!({"path": "a"})).is_err());
        assert!(validate_tool_call("stop_background", &json!({})).is_err());
        assert!(validate_tool_call("stop_background", &json!({"id": "not_a_number"})).is_err());
    }

    #[test]
    fn accepts_valid_calls() {
        assert!(validate_tool_call("run_shell", &json!({"command": "ls", "reason": "test"})).is_ok());
        assert!(validate_tool_call("list_background", &json!({})).is_ok());
        assert!(validate_tool_call("stop_background", &json!({"id": 3})).is_ok());
        assert!(validate_tool_call("setze_plan", &json!({"schritte": ["a", "b"]})).is_ok());
    }

    #[test]
    fn rejects_plan_without_steps() {
        assert!(validate_tool_call("setze_plan", &json!({})).is_err());
        assert!(validate_tool_call("setze_plan", &json!({"schritte": []})).is_err());
        assert!(validate_tool_call("setze_plan", &json!({"schritte": ["", "  "]})).is_err());
        assert!(validate_tool_call("setze_plan", &json!({"schritte": "kein array"})).is_err());
    }

    #[test]
    fn rejects_unknown_tool() {
        assert!(validate_tool_call("does_not_exist", &json!({})).is_err());
    }

    #[test]
    fn fingerprint_is_stable_for_equal_calls() {
        let a = validate_tool_call("read_file", &json!({"path": "/x"})).unwrap();
        let b = validate_tool_call("read_file", &json!({"path": "/x"})).unwrap();
        assert_eq!(a.fingerprint, b.fingerprint);
    }

    #[test]
    fn fingerprint_hashes_long_content_instead_of_embedding_it() {
        let long_content = "x".repeat(1000);
        let v = validate_tool_call("write_file", &json!({"path": "/x", "content": long_content})).unwrap();
        assert!(!v.fingerprint.contains(&"x".repeat(1000)));
    }
}
