//! Bild-Werkzeug: ein Bild ansehen und beschreiben/auslesen lassen (Vision).

use serde_json::Value;

use super::Runner;
use crate::ipc::BackendMsg;

impl Runner {
    /// Ein Bild ansehen und beschreiben lassen — read-only.
    pub(super) async fn execute_view_image(&self, args: &Value) -> String {
        // Pflichtfeld "source" ist bereits durch den Validierungs-Funnel geprüft.
        let source = args["source"].as_str().unwrap_or("").trim();
        let question = args["question"].as_str().map(str::trim).filter(|s| !s.is_empty());

        let _ = self.tx.send(BackendMsg::ToolResult {
            id: self.task_id.clone(),
            ok: true,
            tool: String::new(),
            label: None,
            output: format!("🖼️ Betrachte Bild: {source}"),
            retry_streak: 0,
        });

        match crate::api::vision::describe_image(
            &self.config,
            &self.workspace,
            self.config.api_key.as_deref(),
            source,
            question,
        ).await {
            Ok(text) => text,
            Err(e) => format!("FEHLER beim Betrachten des Bildes: {e}"),
        }
    }
}
