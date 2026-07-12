//! Web-Werkzeuge: Internetsuche, Seiten/PDFs lesen, Bilder herunterladen (CDP-basiert).
//! Alle read-only bzw. harmlos → keine Nutzer-Genehmigung.

use serde_json::Value;

use super::Runner;
use crate::ipc::BackendMsg;
use crate::web::cdp_search::SearchResult;

/// Formatiert Suchtreffer einheitlich — für Browser- und Ersatzsuche.
fn format_search_results(query: &str, results: &[SearchResult], note: Option<&str>) -> String {
    let mut out = format!("Suchergebnisse für \"{query}\":\n");
    if let Some(n) = note {
        out.push_str(n);
        out.push('\n');
    }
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

impl Runner {
    /// Websuche über das CDP-Modul.
    pub(super) async fn execute_web_search(&mut self, args: &Value) -> String {
        // Pflichtfeld "query" ist bereits durch den Validierungs-Funnel geprüft.
        let query = args["query"].as_str().unwrap_or("").trim().to_string();

        let _ = self.tx.send(BackendMsg::ToolResult {
            id: self.task_id.clone(),
            ok: true,
            tool: String::new(),
            label: None,
            output: format!("🔍 Suche im Internet: {query}"),
            retry_streak: 0,
        });

        let debug = if self.config.debug { 1 } else { 0 };
        match crate::web::search_web(&mut self.browser_session, &self.workspace, &query, None, debug).await {
            Ok(results) if !results.is_empty() => format_search_results(&query, &results, None),
            Ok(_) => format!("Keine Treffer für \"{query}\" gefunden."),
            // Browser-Suche gescheitert (kein Browser installiert, CDP-Fehler, Timeout):
            // browserlose Ersatzsuche versuchen, bevor ein Fehler gemeldet wird.
            Err(cdp_err) => {
                tracing::warn!("Browser-Suche fehlgeschlagen ({cdp_err}) — versuche Ersatzsuche ohne Browser");
                self.browser_session = None;
                match crate::web::fallback_search::search_fallback(&query).await {
                    Ok(results) => format_search_results(
                        &query,
                        &results,
                        Some("Hinweis: Browser-Suche war nicht möglich — Ergebnisse stammen aus der einfachen Ersatzsuche."),
                    ),
                    Err(fb_err) => format!(
                        "FEHLER bei der Websuche: {cdp_err} (Ersatzsuche ohne Browser scheiterte ebenfalls: {fb_err})"
                    ),
                }
            }
        }
    }

    /// Eine konkrete Webseite (oder PDF-URL) auslesen.
    pub(super) async fn execute_read_url(&mut self, args: &Value) -> String {
        // Pflichtfeld "url" ist bereits durch den Validierungs-Funnel geprüft.
        let url = args["url"].as_str().unwrap_or("").trim().to_string();

        let debug = if self.config.debug { 1 } else { 0 };

        // PDF-Seiten separat behandeln: herunterladen + Text extrahieren statt Browser-Render.
        if crate::web::pdf_read::is_probably_pdf_url(&url) {
            let _ = self.tx.send(BackendMsg::ToolResult {
                id: self.task_id.clone(),
                ok: true,
                tool: String::new(),
                label: None,
                output: format!("📕 Lese PDF: {url}"),
                retry_streak: 0,
            });
            return match crate::web::pdf_read::read_pdf_url(&self.workspace, &url, 2000, debug).await {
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
            retry_streak: 0,
        });

        match crate::web::read_url(&mut self.browser_session, &self.workspace, &url, 2000, debug).await {
            Ok(text) if !text.trim().is_empty() => text,
            Ok(_) => format!("Die Seite {url} wurde geöffnet, enthielt aber keinen lesbaren Text."),
            // Browser nicht verfügbar/gescheitert → einfaches Lesen ohne Browser versuchen.
            Err(cdp_err) => {
                tracing::warn!("Browser-Lesen fehlgeschlagen ({cdp_err}) — versuche Lesen ohne Browser");
                self.browser_session = None;
                match crate::web::fallback_search::read_url_fallback(&url, 2000).await {
                    Ok(text) => format!(
                        "[Hinweis: ohne Browser gelesen — JS-Inhalte fehlen eventuell]\n{text}"
                    ),
                    Err(fb_err) => format!(
                        "FEHLER beim Lesen der Seite: {cdp_err} (Lesen ohne Browser scheiterte ebenfalls: {fb_err})"
                    ),
                }
            }
        }
    }

    /// Klickt auf ein Element der zuletzt geöffneten Seite und liest die neue Seite aus.
    pub(super) async fn execute_click_link(&mut self, args: &Value) -> String {
        // Pflichtfeld "target" ist bereits durch den Validierungs-Funnel geprüft.
        let target = args["target"].as_str().unwrap_or("").trim().to_string();

        let _ = self.tx.send(BackendMsg::ToolResult {
            id: self.task_id.clone(),
            ok: true,
            tool: String::new(),
            label: None,
            output: format!("🖱️ Klicke: {target}"),
            retry_streak: 0,
        });

        let debug = if self.config.debug { 1 } else { 0 };
        match crate::web::click_link(&mut self.browser_session, &target, 2000, debug).await {
            Ok(text) if !text.trim().is_empty() => text,
            Ok(_) => format!("Nach dem Klick auf \"{target}\" wurde kein lesbarer Text gefunden."),
            Err(e) => {
                tracing::warn!("click_link fehlgeschlagen ({e})");
                format!("FEHLER beim Klicken auf \"{target}\": {e}")
            }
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
            retry_streak: 0,
        });

        let debug = if self.config.debug { 1 } else { 0 };
        match crate::web::download_image(&self.workspace, source, output_path, debug).await {
            Ok(saved) => format!("Bild gespeichert: {saved}"),
            Err(e) => format!("FEHLER beim Herunterladen des Bildes: {e}"),
        }
    }
}
