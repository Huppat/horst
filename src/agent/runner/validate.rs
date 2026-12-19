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

/// Kanonische Liste aller Werkzeug-Namen — dient als Referenz für den
/// Exhaustivitätstest bei `check_exhaustivity()`.
const TOOL_NAMES: &[&str] = &[
    "run_shell",
    "read_file",
    "write_file",
    "list_dir",
    "notify",
    "web_search",
    "read_url",
    "click_link",
    "download_image",
    "search_files",
    "search_in_files",
    "edit_file",
    "view_image",
    "list_background",
    "stop_background",
    "dbus_call",
    "dbus_introspect",
    "setze_plan",
    "frage_nutzer",
    "merke_dir",
    "erinnere_dich",
    "lies_anleitung",
    "lies_fenster",
    "klicke_element",
    "schreibe_in_feld",
    "interaktiver_befehl",
];

/// Stellt sicher, dass `required_string_fields()` alle Tools aus `tools::tool_definitions()`
/// abdeckt — und umgekehrt. Panik bei Divergenz, damit Synchronisation nicht schleichend
/// zerfällt.
pub fn check_exhaustivity() {
    let defs = crate::agent::tools::tool_definitions();
    let defined: std::collections::HashSet<&str> = defs.iter().map(|t| t.function.name.as_str()).collect();
    let validated: std::collections::HashSet<&str> = TOOL_NAMES.iter().copied().collect();

    let missing_in_validate = defined.iter().filter(|n| !validated.contains(*n)).collect::<Vec<_>>();
    let missing_in_tools = validated.iter().filter(|n| !defined.contains(*n)).collect::<Vec<_>>();

    if !missing_in_validate.is_empty() || !missing_in_tools.is_empty() {
        panic!(
            "validate.rs TOOL_NAMES divergiert von tools::tool_definitions():\n\
             fehlend in validate: {:?}\n\
             fehlend in tools:   {:?}",
            missing_in_validate, missing_in_tools
        );
    }
}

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
        // `reason` ist hier kein Pflichtfeld: verlangt wird der Satz erst in execute_shell,
        // und nur für Befehle, die eingreifen (safety::begruendung_pflichtig).
        "run_shell" => &["command"],
        "read_file" => &["path"],
        "write_file" => &["path", "content"],
        "list_dir" => &["path"],
        "notify" => &["title", "message"],
        "web_search" => &["query"],
        "read_url" => &["url"],
        "click_link" => &["target"],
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
        "interaktiver_befehl" => &["command", "reason"],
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
        // Der Zähler ist Pflicht: fehlt er, steht der Plan still auf Schritt 1 und ein
        // nachgezogener Fortschritt ist in derselben Runde wieder verloren.
        if args.get("aktueller_schritt").and_then(Value::as_u64).is_none() {
            return Err(
                "FEHLER: 'setze_plan' braucht die ganze Zahl 'aktueller_schritt' (Nummer des \
                nächsten offenen Schritts; Anzahl + 1, wenn alles erledigt ist)."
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
