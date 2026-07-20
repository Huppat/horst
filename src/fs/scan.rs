use anyhow::{anyhow, Result};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

use crate::fs::path::resolve_workspace_path;

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub max_files: usize,
    pub max_file_size: u64,
    pub skip_dirs: Vec<String>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_files: 5000,
            max_file_size: 512 * 1024,
            skip_dirs: vec![
                ".git".into(),
                "node_modules".into(),
                "target".into(),
                "build".into(),
                "dist".into(),
                ".cache".into(),
                "__pycache__".into(),
                "sessions".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DirectoryEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContentMatch {
    pub path: String,
    pub line: usize,
    pub snippet: String,
}

pub fn list_directory(
    workspace: &Path,
    requested_path: &str,
    max_entries: usize,
) -> Result<(PathBuf, Vec<DirectoryEntry>)> {
    let resolved = resolve_workspace_path(workspace, requested_path)?;
    if !resolved.is_dir() {
        return Err(anyhow!("not a directory: {}", resolved.display()));
    }

    // Deliberately read the directory on every call. Nothing is cached or
    // written into session memory, so later tasks cannot see stale entries.
    let mut entries = Vec::new();
    for entry in fs::read_dir(&resolved)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = entry.metadata().ok();
        let kind = if metadata.as_ref().is_some_and(|value| value.is_dir()) {
            "directory"
        } else if metadata.as_ref().is_some_and(|value| value.is_file()) {
            "file"
        } else if metadata.as_ref().is_some_and(|value| value.file_type().is_symlink()) {
            "symlink"
        } else {
            "other"
        };

        entries.push(DirectoryEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            path: display_path(workspace, &path),
            kind: kind.to_string(),
            bytes: metadata
                .as_ref()
                .filter(|value| value.is_file())
                .map(|value| value.len()),
        });
        if entries.len() >= max_entries {
            break;
        }
    }

    entries.sort_by(|left, right| {
        let left_dir = left.kind == "directory";
        let right_dir = right.kind == "directory";
        right_dir
            .cmp(&left_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    entries.truncate(max_entries);
    Ok((resolved, entries))
}

pub fn scan_files_with_options(root: &Path, options: &ScanOptions) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    scan_dir(root, root, options, &mut files)?;
    Ok(files)
}

fn scan_dir(root: &Path, dir: &Path, options: &ScanOptions, out: &mut Vec<PathBuf>) -> Result<()> {
    if out.len() >= options.max_files {
        return Ok(());
    }

    for entry in fs::read_dir(dir)? {
        if out.len() >= options.max_files {
            break;
        }

        let entry = entry?;
        let path = entry.path();

        if path.is_dir() {
            if should_skip_dir(&path, options) {
                continue;
            }
            scan_dir(root, &path, options, out)?;
            continue;
        }

        if path.is_file() {
            let rel = path.strip_prefix(root)?.to_path_buf();
            out.push(rel);
        }
    }

    Ok(())
}

fn should_skip_dir(path: &Path, options: &ScanOptions) -> bool {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    options.skip_dirs.iter().any(|skip| skip == name)
}

pub fn search_files(root: &Path, query: &str) -> Result<Vec<PathBuf>> {
    search_files_with_options(root, query, &ScanOptions::default())
}

pub fn search_files_with_options(
    root: &Path,
    query: &str,
    options: &ScanOptions,
) -> Result<Vec<PathBuf>> {
    let query_lower = query.to_lowercase();
    let results = scan_files_with_options(root, options)?
        .into_iter()
        .filter(|path| path.to_string_lossy().to_lowercase().contains(&query_lower))
        .take(50)
        .collect();
    Ok(results)
}

pub fn search_content(root: &Path, query: &str) -> Result<Vec<ContentMatch>> {
    search_content_with_options(root, query, &ScanOptions::default())
}

pub fn search_content_with_options(
    root: &Path,
    query: &str,
    options: &ScanOptions,
) -> Result<Vec<ContentMatch>> {
    let query = query.trim();
    if query.is_empty() {
        return Err(anyhow!("search_project requires a non-empty query"));
    }

    let query_lower = query.to_lowercase();
    let mut results = Vec::new();

    for rel in scan_files_with_options(root, options)? {
        let full = root.join(&rel);
        let metadata = match fs::metadata(&full) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if metadata.len() > options.max_file_size {
            continue;
        }

        let content = match fs::read_to_string(&full) {
            Ok(content) => content,
            Err(_) => continue,
        };

        for (index, line) in content.lines().enumerate() {
            if line.to_lowercase().contains(&query_lower) {
                results.push(ContentMatch {
                    path: rel.to_string_lossy().to_string(),
                    line: index + 1,
                    snippet: line.trim().chars().take(240).collect(),
                });
                if results.len() >= 50 {
                    return Ok(results);
                }
            }
        }
    }

    Ok(results)
}

fn display_path(workspace: &Path, path: &Path) -> String {
    path.strip_prefix(workspace)
        .map(|relative| {
            if relative.as_os_str().is_empty() {
                ".".to_string()
            } else {
                relative.to_string_lossy().to_string()
            }
        })
        .unwrap_or_else(|_| path.to_string_lossy().to_string())
}
