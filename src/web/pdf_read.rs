use anyhow::{anyhow, Result};
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn is_probably_pdf_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.ends_with(".pdf")
        || lower.contains(".pdf?")
        || lower.contains(".pdf#")
        || lower.contains("content-type=application/pdf")
}

pub async fn read_pdf_url(workspace: &Path, url: &str, max_words: usize, debug: u8) -> Result<String> {
    let max_words = max_words.min(10_000);
    let pdf_dir = workspace.join("tmp").join("pdf_reads");
    std::fs::create_dir_all(&pdf_dir)?;

    let pdf_path = pdf_dir.join(pdf_filename(url));
    if debug >= 1 {
        println!("[DEBUG:pdf] download {} -> {}", url, pdf_path.display());
    }

    let response = reqwest::get(url).await?;
    if !response.status().is_success() {
        return Err(anyhow!("PDF download failed with status {}", response.status()));
    }

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();

    let bytes = response.bytes().await?;
    if bytes.is_empty() {
        return Err(anyhow!("PDF download returned 0 bytes"));
    }

    std::fs::write(&pdf_path, &bytes)?;

    if debug >= 1 {
        println!(
            "[DEBUG:pdf] saved PDF: {} bytes, content-type={}",
            bytes.len(),
            content_type
        );
    }

    let output = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8"])
        .arg(&pdf_path)
        .arg("-")
        .output()
        .map_err(|err| {
            anyhow!(
                "pdftotext failed to start: {}. Install poppler-utils, e.g. sudo apt install poppler-utils",
                err
            )
        })?;

    if !output.status.success() {
        return Err(anyhow!(
            "pdftotext failed with exit {}: {}",
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let normalized = normalize_pdf_text(&text);
    if normalized.trim().is_empty() {
        return Err(anyhow!(
            "PDF downloaded but no embedded text was extracted. This PDF may be scanned/image-only and would need OCR: {}",
            pdf_path.display()
        ));
    }

    let limited = limit_words(&normalized, max_words);
    Ok(format!(
        "PDF text extracted from '{}'\nSaved PDF: {}\nContent-Type: {}\nWords returned: {} / approx {}\n\n{}",
        url,
        pdf_path.display(),
        if content_type.trim().is_empty() { "unknown" } else { content_type.trim() },
        count_words(&limited),
        count_words(&normalized),
        limited
    ))
}

/// Liest den Text aus einer LOKALEN PDF-Datei (per pdftotext, kein Download).
pub fn read_pdf_file(path: &Path, max_words: usize) -> Result<String> {
    let max_words = max_words.min(10_000);
    if !path.exists() {
        return Err(anyhow!("PDF nicht gefunden: {}", path.display()));
    }

    let output = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8"])
        .arg(path)
        .arg("-")
        .output()
        .map_err(|err| {
            anyhow!(
                "pdftotext konnte nicht gestartet werden: {}. Installiere poppler-utils (sudo apt install poppler-utils)",
                err
            )
        })?;

    if !output.status.success() {
        return Err(anyhow!(
            "pdftotext fehlgeschlagen: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let normalized = normalize_pdf_text(&String::from_utf8_lossy(&output.stdout));
    if normalized.trim().is_empty() {
        return Err(anyhow!(
            "Aus dem PDF konnte kein Text extrahiert werden (evtl. ein gescanntes Bild-PDF, das OCR bräuchte): {}",
            path.display()
        ));
    }

    Ok(limit_words(&normalized, max_words))
}

fn pdf_filename(url: &str) -> String {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    let mut base = url
        .rsplit('/')
        .next()
        .unwrap_or("document.pdf")
        .split('?')
        .next()
        .unwrap_or("document.pdf")
        .split('#')
        .next()
        .unwrap_or("document.pdf")
        .to_string();

    if base.trim().is_empty() {
        base = "document.pdf".to_string();
    }

    base = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .take(80)
        .collect();

    if !base.to_ascii_lowercase().ends_with(".pdf") {
        base.push_str(".pdf");
    }

    format!("{}_{}", stamp, base)
}

fn normalize_pdf_text(text: &str) -> String {
    text.lines()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\n\n\n", "\n\n")
}

fn limit_words(text: &str, max_words: usize) -> String {
    if max_words == 0 {
        return String::new();
    }

    let mut out = String::new();
    let mut count = 0usize;

    for word in text.split_whitespace() {
        if count >= max_words {
            out.push_str("\n\n[PDF text truncated at max_words limit]\n");
            break;
        }

        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        count += 1;
    }

    out
}

fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}
