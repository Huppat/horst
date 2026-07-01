use anyhow::{anyhow, Context, Result};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::fs::path::resolve_workspace_path;

#[derive(Debug, Clone)]
pub struct WriteFileOutput {
    pub requested_path: String,
    pub bytes: usize,
    pub created: bool,
}

pub fn write_text_file(
    workspace: &Path,
    requested_path: &str,
    content: &str,
    append: bool,
) -> Result<WriteFileOutput> {
    let requested_path = requested_path.trim();
    if requested_path.is_empty() {
        return Err(anyhow!("write_file requires a non-empty path"));
    }

    let resolved_path = resolve_workspace_path(workspace, requested_path)?;
    if resolved_path.is_dir() {
        return Err(anyhow!(
            "cannot write text to directory {}",
            resolved_path.display()
        ));
    }

    if let Some(parent) = resolved_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating parent directory {}", parent.display()))?;
    }

    let created = !resolved_path.exists();

    // Anhängen: Inhalt ans Dateiende schreiben (Datei anlegen, falls sie fehlt).
    // Für stückweises Schreiben großer Dateien (erst Grundgerüst, dann ergänzen).
    if append {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&resolved_path)
            .with_context(|| format!("opening {} for append", resolved_path.display()))?;
        file.write_all(content.as_bytes())
            .with_context(|| format!("appending to {}", resolved_path.display()))?;
        file.sync_all()
            .with_context(|| format!("syncing {}", resolved_path.display()))?;
        return Ok(WriteFileOutput {
            requested_path: requested_path.to_string(),
            bytes: content.len(),
            created,
        });
    }
    let temp_path = temporary_sibling_path(&resolved_path)?;
    let write_result = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp_path)
            .with_context(|| format!("creating temporary file {}", temp_path.display()))?;
        file.write_all(content.as_bytes())
            .with_context(|| format!("writing temporary file {}", temp_path.display()))?;
        file.sync_all()
            .with_context(|| format!("syncing temporary file {}", temp_path.display()))?;

        #[cfg(windows)]
        if resolved_path.exists() {
            fs::remove_file(&resolved_path)
                .with_context(|| format!("replacing {}", resolved_path.display()))?;
        }

        fs::rename(&temp_path, &resolved_path).with_context(|| {
            format!(
                "moving temporary file {} to {}",
                temp_path.display(),
                resolved_path.display()
            )
        })?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    write_result?;

    Ok(WriteFileOutput {
        requested_path: requested_path.to_string(),
        bytes: content.len(),
        created,
    })
}

fn temporary_sibling_path(target: &Path) -> Result<PathBuf> {
    let parent = target
        .parent()
        .ok_or_else(|| anyhow!("target path has no parent: {}", target.display()))?;
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("sancho-file");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    Ok(parent.join(format!(
        ".{name}.sancho-{}-{nanos:x}.tmp",
        std::process::id()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overwrite_replaces_content() {
        let dir = std::env::temp_dir().join(format!("horst-write-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        write_text_file(&dir, "a.txt", "erst", false).unwrap();
        write_text_file(&dir, "a.txt", "zweit", false).unwrap();
        let got = fs::read_to_string(dir.join("a.txt")).unwrap();
        assert_eq!(got, "zweit");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_grows_file() {
        let dir = std::env::temp_dir().join(format!("horst-append-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        write_text_file(&dir, "b.txt", "teil1\n", true).unwrap();
        write_text_file(&dir, "b.txt", "teil2\n", true).unwrap();
        let got = fs::read_to_string(dir.join("b.txt")).unwrap();
        assert_eq!(got, "teil1\nteil2\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
