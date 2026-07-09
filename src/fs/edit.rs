use anyhow::{anyhow, Result};
use std::path::Path;

use crate::fs::read::read_text_file;
use crate::fs::write::write_text_file;

#[derive(Debug, Clone)]
pub struct StrReplaceOutput {
    pub requested_path: String,
    pub bytes: usize,
    pub replacements: usize,
}

/// Zeigt die umgebenden Zeilen (context_lines davor/nachher) mit Zeilennummern.
/// Gibt None zurück, wenn needle nicht gefunden wird.
#[allow(dead_code)]
fn find_occurrence_context(
    haystack: &str,
    needle: &str,
    context_lines: usize,
) -> Option<String> {
    let haystack_lines: Vec<&str> = haystack.lines().collect();
    let needle_lines: Vec<&str> = needle.lines().collect();

    // Suche needle als substring in haystack
    if let Some(pos) = haystack.find(needle) {
        // Finde die Zeilenposition
        let before = &haystack[..pos];
        let start_line = before.lines().count();

        let total = haystack_lines.len();
        let ctx_start = start_line.saturating_sub(context_lines);
        let ctx_end = (start_line + needle_lines.len() + context_lines).min(total);

        let mut result = String::new();
        for (i, line) in haystack_lines.iter().enumerate().take(ctx_end).skip(ctx_start) {
            result.push_str(&format!("  {:>4}: {}\n", ctx_start + i + 1, line));
        }
        Some(result)
    } else {
        None
    }
}

/// Gibt die ersten N Zeilen der Datei mit Zeilennummern zurück.
fn first_lines(file_content: &str, count: usize) -> String {
    let total = file_content.lines().count();
    let show = count.min(total);
    let mut result = String::new();
    for (i, line) in file_content.lines().enumerate().take(show) {
        result.push_str(&format!("  {:>4}: {}\n", i + 1, line));
    }
    if total > show {
        result.push_str(&format!("  [... {} weitere Zeilen ...]\n", total - show));
    }
    result
}

/// Replace exactly one occurrence of `old` with `new` in a UTF-8 text file.
///
/// Fails if `old` is empty, is not found, or appears more than once. Requiring a
/// unique match keeps edits unambiguous: the model must provide enough surrounding
/// context to target a single location.
///
/// Bei Fehlern wird zusätzlicher Kontext angezeigt, damit das Modell den richtigen
/// Text nachschauen kann.
pub fn str_replace(
    workspace: &Path,
    requested_path: &str,
    old: &str,
    new: &str,
) -> Result<StrReplaceOutput> {
    if old.is_empty() {
        return Err(anyhow!("str_replace requires a non-empty 'old' string"));
    }

    let file = read_text_file(workspace, requested_path)?;

    let occurrences = file.content.matches(old).count();
    if occurrences == 0 {
        // Zeige die ersten 10 Zeilen der Datei als Kontext
        let context = first_lines(&file.content, 10);
        return Err(anyhow!(
            "str_replace found no occurrence of the 'old' text in {}\n\n\
             Kontext (erste 10 Zeilen):\n{}",
            file.resolved_path.display(),
            context
        ));
    }
    if occurrences > 1 {
        // Zeige Kontext für jede Fundstelle
        let mut context = String::new();
        let mut search_start = 0;
        for fundstelle in 1..=occurrences {
            if let Some(pos) = file.content[search_start..].find(old) {
                let abs_pos = search_start + pos;
                let needle_lines: Vec<&str> = old.lines().collect();
                let before = &file.content[..abs_pos];
                let start_line = before.lines().count();
                let total = file.content.lines().count();
                let ctx_start = start_line.saturating_sub(3);
                let ctx_end = (start_line + needle_lines.len() + 3).min(total);

                context.push_str(&format!("\n--- Fundstelle {fundstelle} (Zeile {start_line}) ---\n"));
                let haystack_lines: Vec<&str> = file.content.lines().collect();
                for (i, line) in haystack_lines.iter().enumerate().take(ctx_end).skip(ctx_start) {
                    context.push_str(&format!("  {:>4}: {}\n", ctx_start + i + 1, line));
                }
                search_start = abs_pos + old.len();
            }
        }
        return Err(anyhow!(
            "str_replace found {} occurrences of the 'old' text in {}; provide more surrounding context so exactly one location matches{}",
            occurrences,
            file.resolved_path.display(),
            context
        ));
    }

    let updated = file.content.replacen(old, new, 1);
    let written = write_text_file(workspace, requested_path, &updated, false)?;

    Ok(StrReplaceOutput {
        requested_path: written.requested_path,
        bytes: written.bytes,
        replacements: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn test_workspace(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("horst-edit-test-{name}-{}", std::process::id()));
        let _ = fs::create_dir_all(&d);
        d
    }

    #[test]
    fn first_lines_zeigt_zahlen_mit_linien() {
        let content = "line1\nline2\nline3\nline4\nline5\n";
        let result = first_lines(content, 3);
        assert!(result.contains(": line1"));
        assert!(result.contains(": line2"));
        assert!(result.contains(": line3"));
        assert!(result.contains("[... 2 weitere Zeilen ...]"));
    }

    #[test]
    fn str_replace_fundstelle_0_zeigt_kontext() {
        let ws = test_workspace("null");
        let path = "test.txt";
        fs::write(&ws.join(path), "alpha\nbeta\ngamma\ndelta\n").unwrap();

        let err = str_replace(&ws, path, "NICHT_VORHANDEN", "xyz").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Kontext (erste 10 Zeilen)"));
        assert!(msg.contains(": alpha"));
        assert!(msg.contains(": beta"));
    }

    #[test]
    fn str_replace_mehrere_fundstellen_zeigen_kontext() {
        let ws = test_workspace("multi");
        let path = "test.txt";
        fs::write(&ws.join(path), "x = 1\ny = 2\nx = 3\nz = 4\nx = 5\n").unwrap();

        // "x =" kommt 3× vor (Zeilen 1, 3, 5)
        let err = str_replace(&ws, path, "x =", "a =").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("occurrences"));
        assert!(msg.contains("Fundstelle 1"));
        assert!(msg.contains("Fundstelle 2"));
        assert!(msg.contains("Fundstelle 3"));
    }

    #[test]
    fn find_occurrence_context_finde_position() {
        let haystack = "line1\nline2\nline3\nline4\nline5\n";
        let needle = "line3";
        let ctx = find_occurrence_context(haystack, needle, 1).unwrap();
        assert!(ctx.contains("line2"));
        assert!(ctx.contains("line3"));
        assert!(ctx.contains("line4"));
    }

    #[test]
    fn find_occurrence_context_nicht_gefunden() {
        let haystack = "line1\nline2\nline3\n";
        let needle = "nicht_da";
        assert!(find_occurrence_context(haystack, needle, 1).is_none());
    }
}
