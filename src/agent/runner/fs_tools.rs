//! Datei-Werkzeuge: lesen (inkl. PDF), schreiben, gezielt ersetzen, auflisten, suchen.

use serde_json::Value;

use super::Runner;
use crate::fs;

impl Runner {
    /// Den Such-Ordner bestimmen: angegebener Unterpfad oder der Workspace.
    fn search_root(&self, args: &Value) -> std::path::PathBuf {
        match args["path"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            Some(p) => fs::path::resolve_workspace_path(&self.workspace, p)
                .unwrap_or_else(|_| self.workspace.clone()),
            None => self.workspace.clone(),
        }
    }

    pub(super) fn execute_search_files(&self, args: &Value) -> String {
        // Pflichtfeld "query" ist bereits durch den Validierungs-Funnel geprüft (nicht leer).
        let query = args["query"].as_str().unwrap_or("").trim();
        let root = self.search_root(args);
        match fs::scan::search_files(&root, query) {
            Ok(paths) if !paths.is_empty() => {
                let mut out = format!("{} Datei(en) gefunden für \"{query}\":\n", paths.len());
                for p in paths.iter().take(50) {
                    out.push_str(&format!("📄 {}\n", p.display()));
                }
                out
            }
            // Durchsuchten Ordner immer mitnennen: ohne 'path' wird still der Workspace
            // durchsucht, und ein "nichts gefunden" von dort sah bisher wie ein
            // belastbares Ergebnis für den eigentlich gemeinten Ordner aus.
            Ok(_) => format!("Keine Dateien gefunden für \"{query}\" unterhalb von {}.", root.display()),
            Err(e) => format!("FEHLER bei der Dateisuche: {e}"),
        }
    }

    pub(super) fn execute_search_in_files(&self, args: &Value) -> String {
        // Pflichtfeld "query" ist bereits durch den Validierungs-Funnel geprüft (nicht leer).
        let query = args["query"].as_str().unwrap_or("").trim();
        let root = self.search_root(args);
        match fs::scan::search_content(&root, query) {
            Ok(matches) if !matches.is_empty() => {
                let mut out = format!("{} Fundstelle(n) für \"{query}\":\n", matches.len());
                for m in matches.iter().take(50) {
                    out.push_str(&format!("{}:{}: {}\n", m.path, m.line, m.snippet));
                }
                out
            }
            Ok(_) => format!(
                "Kein Treffer für \"{query}\" im Dateiinhalt unterhalb von {}.",
                root.display()
            ),
            Err(e) => format!("FEHLER bei der Inhaltssuche: {e}"),
        }
    }

    /// Hängt das Ergebnis der automatischen Syntax-Prüfung an eine Erfolgsmeldung an.
    /// Die Erfolgsmeldung bleibt davorstehen und eine Klarstellung dahinter: Die Datei ist in
    /// diesem Augenblick längst geschrieben. Ohne beides läse die KI nur „fehlgeschlagen" und
    /// schriebe die ganze Datei neu, statt eine einzige Stelle zu setzen. Live am 19.12.2026:
    /// 23 KB Daten, eine vertauschte Klammer, zwei komplette Neunschreibungen.
    fn with_syntax_check(&self, message: String, requested_path: &str) -> String {
        let Ok(abs) = fs::path::resolve_workspace_path(&self.workspace, requested_path) else {
            return message;
        };
        match super::syntax_check::check_syntax(&abs) {
            Some(Ok(())) => format!("{message} — Syntax OK"),
            Some(Err(err)) => format!(
                "{message} — FEHLER: Der Inhalt ist syntaktisch kaputt, so liegt die Datei auf \
                 der Platte. Nicht die ganze Datei neu schreiben, sondern die Stelle unten \
                 ändern:\n{err}"
            ),
            None => message,
        }
    }

    pub(super) fn execute_edit_file(&self, args: &Value) -> String {
        // Pflichtfelder "path"/"old"/"new" sind bereits durch den Validierungs-Funnel geprüft.
        let path = args["path"].as_str().unwrap_or("").trim();
        let old = args["old"].as_str().unwrap_or("");
        let new = args["new"].as_str().unwrap_or("");
        match fs::edit::str_replace(&self.workspace, path, old, new) {
            Ok(out) => self.with_syntax_check(
                format!(
                    "Datei geändert: {} ({} Ersetzung, {} Bytes)",
                    out.requested_path, out.replacements, out.bytes
                ),
                path,
            ),
            Err(e) => format!("FEHLER: {e}"),
        }
    }

    pub(super) fn execute_read_file(&self, args: &Value) -> String {
        let path = args["path"].as_str().unwrap_or("").trim();

        // PDF? → Text per pdftotext extrahieren statt als UTF-8 zu lesen.
        if crate::web::pdf_read::is_probably_pdf_url(path) {
            return match fs::path::resolve_workspace_path(&self.workspace, path) {
                Ok(abs) => match crate::web::pdf_read::read_pdf_file(&abs, 2000) {
                    Ok(text) => text,
                    Err(e) => format!("FEHLER: {e}"),
                },
                Err(e) => format!("FEHLER: {e}"),
            };
        }

        let offset = args["offset"].as_u64().map(|n| n as usize);
        let limit = args["limit"].as_u64().map(|n| n as usize);

        match fs::read::read_text_file_ranged(&self.workspace, path, offset, limit) {
            Ok(out) => {
                // Startzeile hinter dem Dateiende: ehrlich sagen statt leeren Text liefern.
                if out.start_line == 0 && out.total_lines > 0 {
                    return format!(
                        "FEHLER: offset liegt hinter dem Dateiende — die Datei hat nur {} Zeilen.",
                        out.total_lines
                    );
                }
                // Ganzer Inhalt ohne Kürzung und ohne Ausschnitt-Anfrage → wie bisher.
                if !out.truncated && offset.is_none() && limit.is_none() {
                    return out.content;
                }
                format!(
                    "{}\n[Ausschnitt: Zeilen {}–{} von {} ({} Zeichen). Weiter mit \
                    offset/limit oder search_in_files.]",
                    out.content, out.start_line, out.end_line, out.total_lines, out.total_chars
                )
            }
            Err(e) => format!("FEHLER: {e}"),
        }
    }

    pub(super) fn execute_write_file(&self, args: &Value) -> String {
        let path = args["path"].as_str().unwrap_or("");
        let content = args["content"].as_str().unwrap_or("");
        let append = args["append"].as_bool().unwrap_or(false);
        match fs::write::write_text_file(&self.workspace, path, content, append) {
            Ok(output) => {
                let verb = if append {
                    "An Datei angehängt"
                } else if output.created {
                    "Datei erstellt"
                } else {
                    "Datei überschrieben"
                };
                let message = format!("{verb}: {} ({} Bytes)", output.requested_path, output.bytes);
                // Bei append=true NICHT prüfen: stückweise geschriebene Dateien sind in
                // Zwischenständen naturgemäß unvollständig — der Check käme zu früh.
                if append {
                    message
                } else {
                    self.with_syntax_check(message, path)
                }
            }
            Err(e) => format!("FEHLER: {e}"),
        }
    }

    pub(super) fn execute_list_dir(&self, args: &Value) -> String {
        let path = args["path"].as_str().unwrap_or(".");
        match fs::scan::list_directory(&self.workspace, path, 200) {
            Ok((_, entries)) => {
                if entries.is_empty() {
                    return "Ordner ist leer.".to_string();
                }
                entries.iter()
                    .map(|e| {
                        let kind = if e.kind == "directory" { "📁" } else { "📄" };
                        format!("{kind} {}", e.name)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Err(e) => format!("FEHLER: {e}"),
        }
    }
}
