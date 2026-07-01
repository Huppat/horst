//! Interaktions-Werkzeuge: den Nutzer mitten im Task befragen.

use serde_json::Value;

use super::Runner;

impl Runner {
    pub(super) async fn execute_frage_nutzer(&self, args: &Value) -> String {
        // Pflichtfeld "frage" ist bereits durch den Validierungs-Funnel geprüft.
        let question = args["frage"].as_str().unwrap_or("").trim();
        match self.ask_user(question).await {
            Some(answer) => answer,
            None => "Keine Antwort erhalten (Nutzer hat abgebrochen oder Zeitüberschreitung).".to_string(),
        }
    }
}
