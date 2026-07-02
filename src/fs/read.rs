use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};

use crate::fs::path::resolve_workspace_path;

/// Zeichen-Obergrenze für ein einzelnes read_file-Ergebnis (~16k Tokens bei 4 Zeichen/Token,
/// also rund 7 % eines 225k-Token-Kontextfensters). Schützt den Kontext vor Logdateien und
/// Datenmonstern — normale Quelldateien passen komplett durch.
pub const READ_MAX_CHARS: usize = 64_000;

#[derive(Debug, Clone)]
pub struct ReadFileOutput {
    pub resolved_path: PathBuf,
    pub content: String,
}

/// Ergebnis eines Ausschnitt-Lesens: der (ggf. gekürzte) Inhalt plus ehrliche Metadaten,
/// damit das Tool-Ergebnis sagen kann, was gezeigt wurde und wie es weitergeht.
#[derive(Debug, Clone)]
pub struct RangedReadOutput {
    pub content: String,
    /// 1-basierte Zeilennummern des gezeigten Ausschnitts. Bei leerem Ausschnitt 0/0.
    pub start_line: usize,
    pub end_line: usize,
    pub total_lines: usize,
    pub total_chars: usize,
    /// true, wenn Inhalt weggelassen wurde (limit oder Zeichen-Obergrenze).
    pub truncated: bool,
}

pub fn read_text_file(workspace: &Path, requested_path: &str) -> Result<ReadFileOutput> {
    let requested_path = requested_path.trim();
    if requested_path.is_empty() {
        return Err(anyhow!("read_file requires a non-empty path"));
    }

    let resolved_path = resolve_workspace_path(workspace, requested_path)?;
    let bytes = std::fs::read(&resolved_path)
        .with_context(|| format!("cannot read {}", resolved_path.display()))?;
    let content = String::from_utf8(bytes.clone()).map_err(|_| {
        anyhow!(
            "{} is not valid UTF-8 text; binary file reading is not supported yet",
            resolved_path.display()
        )
    })?;

    Ok(ReadFileOutput {
        resolved_path,
        content,
    })
}

/// Liest eine Datei als Ausschnitt: optional ab Startzeile `offset` (1-basiert), optional
/// höchstens `limit` Zeilen, und in jedem Fall gedeckelt auf `READ_MAX_CHARS` Zeichen.
/// `edit_file` und andere interne Nutzer lesen weiterhin über `read_text_file` (ungekürzt).
pub fn read_text_file_ranged(
    workspace: &Path,
    requested_path: &str,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<RangedReadOutput> {
    let full = read_text_file(workspace, requested_path)?;
    Ok(slice_content(&full.content, offset, limit, READ_MAX_CHARS))
}

/// Die reine Ausschnitt-Logik, getrennt vom Dateisystem (testbar ohne echte Dateien).
fn slice_content(
    content: &str,
    offset: Option<usize>,
    limit: Option<usize>,
    max_chars: usize,
) -> RangedReadOutput {
    let total_chars = content.chars().count();
    let lines: Vec<&str> = content.lines().collect();
    let total_lines = lines.len();

    let start = offset.unwrap_or(1).max(1);
    let start_idx = start - 1;

    // Startzeile hinter dem Dateiende → leerer Ausschnitt mit ehrlichen Metadaten.
    if start_idx >= total_lines {
        return RangedReadOutput {
            content: String::new(),
            start_line: 0,
            end_line: 0,
            total_lines,
            total_chars,
            truncated: false,
        };
    }

    let requested_end = match limit {
        Some(n) => (start_idx + n.max(1)).min(total_lines),
        None => total_lines,
    };

    // Zeilen aufsammeln, bis das angeforderte Ende oder die Zeichen-Obergrenze erreicht ist.
    let mut out = String::new();
    let mut chars_used = 0usize;
    let mut end_idx = start_idx; // exklusiv, wird pro aufgenommener Zeile hochgezählt
    let mut char_capped = false;

    for (i, line) in lines[start_idx..requested_end].iter().enumerate() {
        let line_chars = line.chars().count() + 1; // + Zeilenumbruch
        if chars_used + line_chars > max_chars {
            // Sonderfall: schon die allererste Zeile ist riesig (z.B. minifiziertes JS) —
            // dann ihren Anfang zeigen statt gar nichts.
            if i == 0 {
                out = line.chars().take(max_chars).collect();
                end_idx = start_idx + 1;
            }
            char_capped = true;
            break;
        }
        out.push_str(line);
        out.push('\n');
        chars_used += line_chars;
        end_idx = start_idx + i + 1;
    }

    let line_capped = requested_end < total_lines || start_idx > 0;
    RangedReadOutput {
        content: out,
        start_line: start_idx + 1,
        end_line: end_idx,
        total_lines,
        total_chars,
        truncated: char_capped || line_capped || end_idx < total_lines,
    }
}

#[cfg(test)]
mod tests {
    use super::slice_content;

    fn text(lines: usize) -> String {
        (1..=lines).map(|i| format!("zeile {i}\n")).collect()
    }

    #[test]
    fn small_file_passes_through_untouched() {
        let content = text(10);
        let out = slice_content(&content, None, None, 64_000);
        assert_eq!(out.content, content);
        assert_eq!((out.start_line, out.end_line), (1, 10));
        assert_eq!(out.total_lines, 10);
        assert!(!out.truncated);
    }

    #[test]
    fn offset_and_limit_select_a_window() {
        let content = text(100);
        let out = slice_content(&content, Some(11), Some(5), 64_000);
        assert_eq!(out.content, "zeile 11\nzeile 12\nzeile 13\nzeile 14\nzeile 15\n");
        assert_eq!((out.start_line, out.end_line), (11, 15));
        assert!(out.truncated, "Ausschnitt ist kleiner als die Datei");
    }

    #[test]
    fn char_cap_stops_at_line_boundary() {
        let content = text(1000);
        let out = slice_content(&content, None, None, 100);
        assert!(out.content.chars().count() <= 100);
        assert!(out.content.ends_with('\n'), "am Zeilenende gekappt");
        assert!(out.truncated);
        assert_eq!(out.start_line, 1);
        assert!(out.end_line < 1000);
    }

    #[test]
    fn huge_single_line_shows_its_beginning() {
        let content = "x".repeat(500_000);
        let out = slice_content(&content, None, None, 1000);
        assert_eq!(out.content.chars().count(), 1000);
        assert!(out.truncated);
        assert_eq!((out.start_line, out.end_line), (1, 1));
    }

    #[test]
    fn offset_beyond_end_returns_empty_with_metadata() {
        let content = text(5);
        let out = slice_content(&content, Some(99), None, 64_000);
        assert_eq!(out.content, "");
        assert_eq!((out.start_line, out.end_line), (0, 0));
        assert_eq!(out.total_lines, 5);
        assert!(!out.truncated);
    }

    #[test]
    fn empty_file_is_not_truncated() {
        let out = slice_content("", None, None, 64_000);
        assert_eq!(out.content, "");
        assert_eq!(out.total_lines, 0);
        assert!(!out.truncated);
    }
}
