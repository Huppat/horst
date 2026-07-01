use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};

use crate::fs::path::resolve_workspace_path;

#[derive(Debug, Clone)]
pub struct ReadFileOutput {
    pub resolved_path: PathBuf,
    pub content: String,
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
