//! Interaktions-Werkzeuge: den Nutzer mitten im Task befragen.

use serde_json::Value;

use super::Runner;

impl Runner {
    pub(super) async fn execute_frage_nutzer(&self, args: &Value) -> String {
        // Pflichtfeld "frage" ist bereits durch den Validierungs-Funnel geprüft.
        let question = args["frage"].as_str().unwrap_or("").trim();
        // Optionale Auswahl-Liste: nicht-leere Strings. Leer = Freitext-Antwort.
        let mut options: Vec<String> = args["optionen"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        // Modelle vergessen das optionen-Feld gern und schreiben die Auswahl als
        // "1. … 2. …" in den Fragetext. Dann die Optionen selbst herausparsen, damit
        // der Nutzer trotzdem die klickbare Liste bekommt statt Freitext. Dieselbe
        // gesäuberte Extraktion wie beim Auswahl-Rescue am Task-Ende.
        let mut question = question.to_string();
        if options.is_empty() {
            if let Some((q, parsed)) = extract_choice_question(&question) {
                question = q;
                options = parsed;
            }
        }
        match self.ask_user_choice(&question, options).await {
            Some(answer) => answer,
            None => "Keine Antwort erhalten (Nutzer hat abgebrochen oder Zeitüberschreitung).".to_string(),
        }
    }
}

/// Erkennt, ob eine "finale" Modellantwort in Wahrheit eine Auswahlfrage ist:
/// nummerierte Kandidatenliste plus Wahl-Aufforderung mit Fragezeichen. Liefert
/// (Dialog-Frage, kurze Options-Labels) — oder None, wenn es ein normaler Bericht ist.
pub(super) fn extract_choice_question(text: &str) -> Option<(String, Vec<String>)> {
    let lower = text.to_lowercase();
    let wants_choice = lower.contains('?')
        && ["wähl", "welch", "entscheid", "aussuch", "auswähl", "such dir", "option"]
            .iter()
            .any(|w| lower.contains(w));
    if !wants_choice {
        return None;
    }
    let (_, options) = split_numbered_options(text);
    if options.len() < 2 {
        return None;
    }
    // Labels fürs Dialog-UI: erste Zeile der Option, ohne Markdown-Deko, gekürzt.
    // Bei einzeiligem Format hängt die Wahl-Frage an der letzten Option — den
    // Fragesatz abtrennen (ab letztem Satzpunkt vor dem '?').
    let labels: Vec<String> = options
        .iter()
        .filter_map(|o| {
            let first = o.lines().next()?.replace("**", "").replace('*', "");
            let mut s = first.trim().to_string();
            if let Some(qm) = s.find('?') {
                s = match s[..qm].rfind(['.', '!', ';']) {
                    Some(dot) => s[..=dot].to_string(),
                    None => return None, // Option besteht nur aus der Frage
                };
            }
            let s = s.trim().trim_end_matches([':', '-', '—', ',', '.', ';']).trim();
            if s.is_empty() {
                return None;
            }
            Some(if s.chars().count() > 120 {
                s.chars().take(117).collect::<String>() + "…"
            } else {
                s.to_string()
            })
        })
        .collect();
    if labels.len() < 2 {
        return None;
    }
    // Dialog-Frage: der letzte Fragesatz des Texts (steht meist unter der Liste) —
    // vom letzten '?' rückwärts bis zum vorigen Satzende/Zeilenumbruch.
    let question = text.rfind('?').map(|qm| {
        let start = text[..qm]
            .rfind(['.', '!', '?', '\n'])
            .map(|p| p + 1)
            .unwrap_or(0);
        text[start..=qm].replace("**", "").trim().to_string()
    });
    let question = question
        .filter(|q| !q.is_empty())
        .unwrap_or_else(|| "Welche Option soll ich nehmen?".to_string());
    Some((question, labels))
}

/// Zerlegt einen Fragetext mit eingebetteter nummerierter Aufzählung ("1. xxx", "2) yyy")
/// in Frage-Rest und Optionsliste. Verlangt aufsteigende Nummern ab 1, damit z.B.
/// "Version 2.2.3" mitten im Text nie als Option missverstanden wird. Funktioniert
/// zeilenbasiert UND einzeilig ("Frage? 1. A 2. B 3. C"); literal geschriebene "\n"
/// (Modelle escapen gern doppelt) werden vorab zu echten Umbrüchen.
fn split_numbered_options(text: &str) -> (String, Vec<String>) {
    let text = text.replace("\\n", "\n");

    // Alle Marker "N." / "N)" finden, die am Textanfang, Zeilenanfang oder nach
    // Leerzeichen stehen und deren Nummern die Folge 1, 2, 3, … bilden.
    let bytes = text.as_bytes();
    let mut markers: Vec<(usize, usize)> = Vec::new(); // (Marker-Beginn, Options-Textbeginn)
    let mut expected: u32 = 1;
    let mut i = 0;
    while i < bytes.len() {
        // Auch '*' / '#' / '(' als Grenze: Modelle schreiben Optionen gern als
        // Markdown-Fettdruck ("**1. Redshift-GTK**") oder Überschrift ("### 1. …").
        let at_boundary = i == 0
            || matches!(bytes[i - 1], b' ' | b'\n' | b'\t' | b'*' | b'#' | b'(');
        if at_boundary && bytes[i].is_ascii_digit() {
            let num_end = i + bytes[i..].iter().take(2).take_while(|b| b.is_ascii_digit()).count();
            let after_sep = num_end + 1;
            if num_end < bytes.len()
                && (bytes[num_end] == b'.' || bytes[num_end] == b')')
                && bytes.get(after_sep).map_or(false, |b| *b == b' ' || *b == b'\n')
            {
                if let Ok(n) = text[i..num_end].parse::<u32>() {
                    if n == expected {
                        markers.push((i, after_sep + 1));
                        expected += 1;
                        i = after_sep + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }

    if markers.len() < 2 {
        return (text.trim().to_string(), Vec::new());
    }

    let question = text[..markers[0].0].trim().to_string();
    let mut options = Vec::new();
    for (k, &(_, content_start)) in markers.iter().enumerate() {
        let end = markers.get(k + 1).map_or(text.len(), |&(next_start, _)| next_start);
        let opt = text[content_start..end].trim().trim_end_matches(['.', ',', ';']).trim();
        if !opt.is_empty() {
            options.push(opt.to_string());
        }
    }
    if options.len() < 2 {
        return (text.trim().to_string(), Vec::new());
    }
    (question, options)
}
