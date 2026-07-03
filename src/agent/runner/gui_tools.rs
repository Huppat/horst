//! GUI-Werkzeuge: grafische Fenster über AT-SPI lesen und bedienen.

use serde_json::Value;

use super::Runner;

/// Optionalen Fensternamen aus den Argumenten ziehen (leer = aktives Fenster).
fn window_arg(args: &Value) -> Option<String> {
    args["fenster"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl Runner {
    pub(super) fn execute_lies_fenster(&self, args: &Value) -> String {
        crate::gui::read_window(window_arg(args).as_deref())
    }

    pub(super) fn execute_klicke_element(&self, args: &Value) -> String {
        // "nummer" ist durch den Validierungs-Funnel bereits als u64 geprüft.
        let n = args["nummer"].as_u64().unwrap_or(0);
        crate::gui::click_element(n, window_arg(args).as_deref())
    }

    pub(super) fn execute_schreibe_in_feld(&self, args: &Value) -> String {
        let n = args["nummer"].as_u64().unwrap_or(0);
        let text = args["text"].as_str().unwrap_or("");
        crate::gui::type_into(n, text, window_arg(args).as_deref())
    }
}
