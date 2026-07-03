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

/// Replace exactly one occurrence of `old` with `new` in a UTF-8 text file.
///
/// Fails if `old` is empty, is not found, or appears more than once. Requiring a
/// unique match keeps edits unambiguous: the model must provide enough surrounding
/// context to target a single location.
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
        return Err(anyhow!(
            "str_replace found no occurrence of the 'old' text in {}",
            file.resolved_path.display()
        ));
    }
    if occurrences > 1 {
        return Err(anyhow!(
            "str_replace found {} occurrences of the 'old' text in {}; provide more surrounding context so exactly one location matches",
            occurrences,
            file.resolved_path.display()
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
