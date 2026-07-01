//! Web-Werkzeuge: Internetsuche, Seiten/PDFs lesen, Bilder herunterladen (CDP-basiert).
//! Alle read-only bzw. harmlos → keine Nutzer-Genehmigung.

use serde_json::Value;

use super::Runner;
use crate::ipc::BackendMsg;

impl Runner {
    /// Websuche über das CDP-Modul.
    pub(super) async fn execute_web_search(&self, args: &Value) -> String {
        // Pflichtfeld "query" ist bereits durch den Validierungs-Funnel geprüft.
        let query = args["query"].as_str().unwrap_or("").trim();

        let _ = self.tx.send(BackendMsg::ToolResult {
            id: self.task_id.clone(),
            ok: true,
            tool: String::new(),
            label: None,
            output: format!("🔍 Suche im Internet: {query}"),
        }).await;

        let debug = if self.config.debug { 1 } else { 0 };
        match crate::web::search_web(&self.workspace, query, None, debug).await {
            Ok(results) if !results.is_empty() => {
                let mut out = format!("Suchergebnisse für \"{query}\":\n");
                for (i, r) in results.iter().take(8).enumerate() {
                    out.push_str(&format!(
                        "\n{}. {}\n   {}\n   {}\n",
                        i + 1,
                        r.title,
                        r.url,
                        r.snippet.chars().take(200).collect::<String>()
                    ));
                }
                out
            }
            Ok(_) => format!("Keine Treffer für \"{query}\" gefunden."),
            Err(e) => format!("FEHLER bei der Websuche: {e}"),
        }
    }

    /// Eine konkrete Webseite (oder PDF-URL) auslesen.
    pub(super) async fn execute_read_url(&self, args: &Value) -> String {
        // Pflichtfeld "url" ist bereits durch den Validierungs-Funnel geprüft.
        let url = args["url"].as_str().unwrap_or("").trim();

        let debug = if self.config.debug { 1 } else { 0 };

        // PDF-Seiten separat behandeln: herunterladen + Text extrahieren statt Browser-Render.
        if crate::web::pdf_read::is_probably_pdf_url(url) {
            let _ = self.tx.send(BackendMsg::ToolResult {
                id: self.task_id.clone(),
                ok: true,
                tool: String::new(),
                label: None,
                output: format!("📕 Lese PDF: {url}"),
            }).await;
            return match crate::web::pdf_read::read_pdf_url(&self.workspace, url, 2000, debug).await {
                Ok(text) if !text.trim().is_empty() => text,
                Ok(_) => format!("Das PDF {url} wurde geladen, enthielt aber keinen lesbaren Text."),
                Err(e) => format!("FEHLER beim Lesen des PDF: {e}"),
            };
        }

        let _ = self.tx.send(BackendMsg::ToolResult {
            id: self.task_id.clone(),
            ok: true,
            tool: String::new(),
            label: None,
            output: format!("📄 Lese Seite: {url}"),
        }).await;

        match crate::web::read_url(&self.workspace, url, 2000, debug).await {
            Ok(text) if !text.trim().is_empty() => text,
            Ok(_) => format!("Die Seite {url} wurde geöffnet, enthielt aber keinen lesbaren Text."),
            Err(e) => format!("FEHLER beim Lesen der Seite: {e}"),
        }
    }

    /// Ein Bild aus dem Internet herunterladen und im Workspace speichern.
    pub(super) async fn execute_download_image(&self, args: &Value) -> String {
        // Pflichtfelder "source"/"output_path" sind bereits durch den Validierungs-Funnel geprüft.
        let source = args["source"].as_str().unwrap_or("").trim();
        let output_path = args["output_path"].as_str().unwrap_or("").trim();

        let _ = self.tx.send(BackendMsg::ToolResult {
            id: self.task_id.clone(),
            ok: true,
            tool: String::new(),
            label: None,
            output: format!("🖼️ Lade Bild: {source}"),
        }).await;

        let debug = if self.config.debug { 1 } else { 0 };
        match crate::web::download_image(&self.workspace, source, output_path, debug).await {
            Ok(saved) => format!("Bild gespeichert: {saved}"),
            Err(e) => format!("FEHLER beim Herunterladen des Bildes: {e}"),
        }
    }
}
