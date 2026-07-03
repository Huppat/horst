//! Interaktions-Werkzeuge: den Nutzer mitten im Task befragen.

use serde_json::Value;

use super::Runner;

impl Runner {
    pub(super) async fn execute_frage_nutzer(&self, args: &Value) -> String {
        // Pflichtfeld "frage" ist bereits durch den Validierungs-Funnel geprüft.
        let question = args["frage"].as_str().unwrap_or("").trim();
        // Optionale Auswahl-Liste: nicht-leere Strings. Leer = Freitext-Antwort.
        let options: Vec<String> = args["optionen"]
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
        match self.ask_user_choice(question, options).await {
            Some(answer) => answer,
            None => "Keine Antwort erhalten (Nutzer hat abgebrochen oder Zeitüberschreitung).".to_string(),
        }
    }
}
