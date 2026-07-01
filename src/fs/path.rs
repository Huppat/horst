use anyhow::{anyhow, Result};
use std::path::{Component, Path, PathBuf};

pub fn resolve_workspace_path(workspace: &Path, requested_path: &str) -> Result<PathBuf> {
    let requested_path = requested_path.trim();
    if requested_path.is_empty() {
        return Err(anyhow!("path must not be empty"));
    }

    let expanded = expand_home(requested_path)?;
    let joined = if expanded.is_absolute() {
        expanded
    } else {
        workspace.join(expanded)
    };

    Ok(normalize_lexically(&joined))
}

fn expand_home(requested_path: &str) -> Result<PathBuf> {
    if requested_path == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| anyhow!("HOME is not set"));
    }

    if let Some(rest) = requested_path.strip_prefix("~/") {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| anyhow!("HOME is not set"))?;
        return Ok(home.join(rest));
    }

    Ok(PathBuf::from(requested_path))
}

fn normalize_lexically(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();

    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }

    normalized
}
