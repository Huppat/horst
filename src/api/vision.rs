use anyhow::{anyhow, Context, Result};
use base64::Engine;
use serde_json::json;
use std::path::Path;
use std::time::Duration;

use crate::api::types::ChatResponse;
use crate::config::AppConfig;
use crate::fs::path::resolve_workspace_path;
use crate::net::NetworkPolicy;

/// Describe an image with the configured vision-capable model.
///
/// `source` is either a direct http(s) image URL or a local image path resolved
/// against the workspace. Local images are inlined as a base64 `data:` URL. The
/// request reuses the normal chat completions endpoint with an OpenAI-compatible
/// multimodal user message, so no separate vision endpoint/port is needed.
pub async fn describe_image(
    config: &AppConfig,
    workspace: &Path,
    api_key: Option<&str>,
    source: &str,
    question: Option<&str>,
) -> Result<String> {
    let source = source.trim();
    if source.is_empty() {
        return Err(anyhow!("view_image requires a non-empty image path or URL"));
    }

    // Quelle bestimmen: Remote-/data-URL (direkt senden) oder lokale Datei (konvertierbar).
    // Modelle übergeben Pfade manchmal als file:-URI ("file:/home/…"); ohne Behandlung
    // würde das als RELATIVER Pfad ans Arbeitsverzeichnis geklebt.
    let image = if is_http_url(source) {
        ImageSource::Ready(source.to_string())
    } else if let Some(rest) = source.strip_prefix("data:") {
        ImageSource::Ready(format!("data:{rest}"))
    } else {
        let local = file_uri_to_local_path(source);
        ImageSource::Local(resolve_workspace_path(workspace, &local)?)
    };

    let api_url = format!("{}{}", config.api_base, config.api_path);
    NetworkPolicy::new(config.whitelist.clone(), config.blacklist.clone()).check(&api_url)?;

    let prompt = question
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(
            "Beschreibe dieses Bild. Falls es Text enthält, gib den gesamten Text \
             wörtlich und vollständig wieder — auch Aufgaben, Anweisungen oder Prompts.",
        );

    let timeout_secs = vision_timeout_secs();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()?;

    // Erste Anfrage mit der Originaldatei/-URL.
    let first_url = match &image {
        ImageSource::Ready(url) => url.clone(),
        ImageSource::Local(path) => data_url_from_file(path)?,
    };
    let request = build_vision_request(config, prompt, &first_url);

    match send_vision_request(&client, &api_url, api_key, &request, timeout_secs).await {
        VisionAttempt::Described(text) => Ok(text),
        VisionAttempt::Failed(message) => Err(anyhow!("{message}")),
        // 400 "Failed to load image": bei lokalen Dateien Umwandlung via ImageMagick versuchen.
        VisionAttempt::ImageLoadFailed => {
            let ImageSource::Local(path) = &image else {
                return Err(anyhow!(
                    "vision: das Modell konnte das Bild nicht laden (Remote-/data-Quelle, keine lokale Umwandlung möglich)"
                ));
            };
            let kind = describe_file_kind(path);
            let name = display_name(path);
            match convert_to_png(path).await {
                Ok(png) => {
                    eprintln!(
                        "[Sancho] 🔄 Vision: {name} ist kein direkt ladbares Bild — als {kind} erkannt, via ImageMagick nach PNG konvertiert und erneut gesendet."
                    );
                    let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
                    let data_url = format!("data:image/png;base64,{encoded}");
                    let request = build_vision_request(config, prompt, &data_url);
                    match send_vision_request(&client, &api_url, api_key, &request, timeout_secs).await {
                        VisionAttempt::Described(text) => Ok(text),
                        VisionAttempt::Failed(message) => Err(anyhow!("{message}")),
                        VisionAttempt::ImageLoadFailed => Err(anyhow!(
                            "vision: {name} wurde als {kind} erkannt und nach PNG konvertiert, aber das Modell konnte auch das PNG nicht laden"
                        )),
                    }
                }
                Err(convert_message) => Err(anyhow!(
                    "vision: {name} ist kein darstellbares Bild — erkannt als {kind}. Auch ImageMagick konnte es nicht umwandeln ({convert_message}). Nutze read_file oder run_shell (xxd/strings), um den Inhalt zu prüfen."
                )),
            }
        }
    }
}

/// Vision request timeout in seconds. Large multimodal images can take a while on
/// a busy local server. Override with SANCHO_VISION_TIMEOUT; default 120s.
fn vision_timeout_secs() -> u64 {
    std::env::var("SANCHO_VISION_TIMEOUT")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|&value| value > 0)
        .unwrap_or(120)
}

/// Human-readable reason for a failed HTTP send, so a timeout on a big image is
/// not confused with a hard error.
fn describe_transport_error(error: &reqwest::Error, timeout_secs: u64) -> String {
    if error.is_timeout() {
        format!("timed out after {timeout_secs}s (large image or busy server?)")
    } else if error.is_connect() {
        "could not connect to the model server".to_string()
    } else {
        format!("transport error: {error}")
    }
}

fn is_http_url(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Wandelt eine `file:`-URI in einen lokalen Pfad: Schema (`file://` oder `file:`)
/// strippen und prozent-kodierte Zeichen (z.B. `%20` für Leerzeichen) dekodieren.
/// Normale Pfade bleiben unverändert.
fn file_uri_to_local_path(source: &str) -> String {
    let stripped = source
        .strip_prefix("file://")
        .or_else(|| source.strip_prefix("file:"))
        .unwrap_or(source);
    if stripped.contains('%') {
        urlencoding::decode(stripped)
            .map(|decoded| decoded.into_owned())
            .unwrap_or_else(|_| stripped.to_string())
    } else {
        stripped.to_string()
    }
}

/// Bildquelle: bereits sendefertige URL (http/data) oder lokale Datei (konvertierbar).
enum ImageSource {
    Ready(String),
    Local(std::path::PathBuf),
}

/// Ausgang eines einzelnen Vision-Requests.
enum VisionAttempt {
    Described(String),
    /// 400, weil das Modell das Bild nicht dekodieren konnte → Umwandlung versuchen.
    ImageLoadFailed,
    /// Jeder andere Fehler, bereits als lesbare Meldung.
    Failed(String),
}

fn build_vision_request(config: &AppConfig, prompt: &str, image_url: &str) -> serde_json::Value {
    let mut request = json!({
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": prompt },
                { "type": "image_url", "image_url": { "url": image_url } }
            ]
        }],
    });
    // Temperatur nur senden, wenn gesetzt — sonst entscheidet der Server.
    if let Some(temp) = config.temperature {
        request["temperature"] = json!(temp);
    }
    if let Some(model) = config.model.as_ref().filter(|value| !value.trim().is_empty()) {
        request["model"] = json!(model);
    }
    request
}

async fn send_vision_request(
    client: &reqwest::Client,
    api_url: &str,
    api_key: Option<&str>,
    request: &serde_json::Value,
    timeout_secs: u64,
) -> VisionAttempt {
    // Ein automatischer Retry bei transientem Sendefehler (großes Bild, das der Server
    // noch dekodiert, lässt den ersten Send oft auflaufen).
    let mut attempt = 0u32;
    let response = loop {
        attempt += 1;
        let mut builder = client.post(api_url).json(request);
        if let Some(key) = api_key.filter(|value| !value.trim().is_empty()) {
            builder = builder.header("Authorization", format!("Bearer {key}"));
        }
        match builder.send().await {
            Ok(response) => break response,
            Err(error) => {
                let reason = describe_transport_error(&error, timeout_secs);
                if attempt < 2 {
                    eprintln!("[Sancho] ⏳ Vision: {reason} — neuer Versuch …");
                    continue;
                }
                return VisionAttempt::Failed(format!("vision request failed: {reason}"));
            }
        }
    };

    let status = response.status();
    let body = match response.text().await {
        Ok(body) => body,
        Err(error) => return VisionAttempt::Failed(format!("vision: Antwort nicht lesbar: {error}")),
    };

    if !status.is_success() {
        if status.as_u16() == 400 && is_image_load_error(&body) {
            return VisionAttempt::ImageLoadFailed;
        }
        return VisionAttempt::Failed(format!("vision request failed with status {status}: {body}"));
    }

    match parse_description(&body) {
        Ok(text) => VisionAttempt::Described(text),
        Err(error) => VisionAttempt::Failed(error.to_string()),
    }
}

fn parse_description(body: &str) -> Result<String> {
    let parsed: ChatResponse =
        serde_json::from_str(body).context("vision response was not valid chat JSON")?;
    parsed
        .choices
        .into_iter()
        .next()
        .and_then(|choice| choice.message.content)
        .map(|content| content.trim().to_string())
        .filter(|content| !content.is_empty())
        .ok_or_else(|| anyhow!("vision model returned no text description"))
}

fn is_image_load_error(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    lower.contains("load image") || lower.contains("load audio") || lower.contains("failed to load")
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Datei via ImageMagick `convert` nach PNG umwandeln. Fehlertext ist lesbar (kein Errno).
async fn convert_to_png(path: &Path) -> std::result::Result<Vec<u8>, String> {
    let owned = path.to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        std::process::Command::new("convert")
            .arg(&owned)
            .arg("png:-")
            .output()
    })
    .await
    .map_err(|error| format!("Konvertierungs-Task abgebrochen: {error}"))?;

    match result {
        Ok(output) if output.status.success() && !output.stdout.is_empty() => Ok(output.stdout),
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let line = stderr
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("keine Fehlerausgabe")
                .to_string();
            Err(line)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err("ImageMagick ('convert') ist nicht installiert".to_string())
        }
        Err(error) => Err(format!("'convert' nicht ausführbar: {error}")),
    }
}

/// Dateityp aus den ersten Bytes in Klartext bestimmen (für erklärende Meldungen).
fn describe_file_kind(path: &Path) -> String {
    use std::io::Read;
    let mut buffer = [0u8; 16];
    match std::fs::File::open(path).and_then(|mut file| file.read(&mut buffer)) {
        Ok(count) => classify_magic(&buffer[..count]),
        Err(_) => "nicht lesbare Datei".to_string(),
    }
}

fn classify_magic(bytes: &[u8]) -> String {
    let starts = |sig: &[u8]| bytes.len() >= sig.len() && &bytes[..sig.len()] == sig;
    let at = |off: usize, sig: &[u8]| {
        bytes.len() >= off + sig.len() && &bytes[off..off + sig.len()] == sig
    };

    if starts(&[0x89, 0x50, 0x4E, 0x47]) {
        "PNG-Bild".to_string()
    } else if starts(&[0xFF, 0xD8, 0xFF]) {
        "JPEG-Bild".to_string()
    } else if starts(b"GIF8") {
        "GIF-Bild".to_string()
    } else if starts(b"RIFF") && at(8, b"WEBP") {
        "WebP-Bild".to_string()
    } else if starts(b"BM") {
        "BMP-Bild".to_string()
    } else if starts(&[0x49, 0x49, 0x2A, 0x00]) || starts(&[0x4D, 0x4D, 0x00, 0x2A]) {
        "TIFF-Bild".to_string()
    } else if starts(b"FORM") && at(8, b"ILBM") {
        "IFF/ILBM-Bild (Amiga)".to_string()
    } else if starts(b"FORM") && at(8, b"PBM ") {
        "IFF/PBM-Bild (Amiga)".to_string()
    } else if starts(b"FORM") {
        "IFF-Datei (Amiga)".to_string()
    } else if starts(&[0x00, 0x00, 0x03, 0xF3]) {
        "AmigaOS-Programmdatei (Executable)".to_string()
    } else if starts(&[0x7F, 0x45, 0x4C, 0x46]) {
        "ELF-Programm (Linux/Unix-Executable)".to_string()
    } else if starts(b"MZ") {
        "Windows-Programm (EXE/PE)".to_string()
    } else if starts(&[0xFE, 0xED, 0xFA, 0xCE])
        || starts(&[0xFE, 0xED, 0xFA, 0xCF])
        || starts(&[0xCF, 0xFA, 0xED, 0xFE])
        || starts(&[0xCE, 0xFA, 0xED, 0xFE])
        || starts(&[0xCA, 0xFE, 0xBA, 0xBE])
    {
        "macOS-Programm (Mach-O)".to_string()
    } else if starts(&[0x50, 0x4B, 0x03, 0x04]) || starts(&[0x50, 0x4B, 0x05, 0x06]) {
        "ZIP-Archiv".to_string()
    } else if starts(&[0x1F, 0x8B]) {
        "gzip-Archiv".to_string()
    } else if starts(b"%PDF") {
        "PDF-Dokument".to_string()
    } else if bytes.is_empty() {
        "leere Datei".to_string()
    } else {
        let hex: Vec<String> = bytes.iter().take(8).map(|byte| format!("{byte:02X}")).collect();
        format!("unbekanntes Format (Bytes: {})", hex.join(" "))
    }
}

fn data_url_from_file(resolved: &Path) -> Result<String> {
    let bytes = std::fs::read(resolved)
        .with_context(|| format!("cannot read image {}", resolved.display()))?;
    if bytes.is_empty() {
        return Err(anyhow!("image file is empty: {}", resolved.display()));
    }
    let mime = mime_for_extension(resolved);
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{mime};base64,{encoded}"))
}

fn mime_for_extension(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        _ => "image/png",
    }
}

#[cfg(test)]
mod file_uri_tests {
    use super::file_uri_to_local_path;

    #[test]
    fn strips_file_scheme_variants() {
        assert_eq!(file_uri_to_local_path("file:/home/x.jpg"), "/home/x.jpg");
        assert_eq!(file_uri_to_local_path("file:///home/x.jpg"), "/home/x.jpg");
    }

    #[test]
    fn decodes_percent_encoding() {
        assert_eq!(
            file_uri_to_local_path("file:///home/a%20b.png"),
            "/home/a b.png"
        );
    }

    #[test]
    fn keeps_literal_spaces_in_unencoded_uri() {
        assert_eq!(
            file_uri_to_local_path("file:/home/hubi/Bilder/Bildschirmfoto vom 2026.jpeg"),
            "/home/hubi/Bilder/Bildschirmfoto vom 2026.jpeg"
        );
    }

    #[test]
    fn leaves_plain_paths_unchanged() {
        assert_eq!(file_uri_to_local_path("/home/plain.png"), "/home/plain.png");
        assert_eq!(file_uri_to_local_path("image.png"), "image.png");
    }
}

#[cfg(test)]
mod classify_tests {
    use super::classify_magic;

    #[test]
    fn recognizes_real_images() {
        assert_eq!(classify_magic(&[0x89, 0x50, 0x4E, 0x47, 0x0D]), "PNG-Bild");
        assert_eq!(classify_magic(&[0xFF, 0xD8, 0xFF, 0xE0]), "JPEG-Bild");
        assert_eq!(classify_magic(b"GIF89a"), "GIF-Bild");
        let mut webp = Vec::from(*b"RIFF\0\0\0\0WEBPVP8 ");
        webp.truncate(16);
        assert_eq!(classify_magic(&webp), "WebP-Bild");
    }

    #[test]
    fn recognizes_amiga_iff_ilbm() {
        let mut iff = Vec::from(*b"FORM\0\0\0\0ILBMBMHD");
        iff.truncate(16);
        assert_eq!(classify_magic(&iff), "IFF/ILBM-Bild (Amiga)");
    }

    #[test]
    fn recognizes_executables_and_archives() {
        assert_eq!(classify_magic(&[0x00, 0x00, 0x03, 0xF3]), "AmigaOS-Programmdatei (Executable)");
        assert_eq!(classify_magic(&[0x7F, 0x45, 0x4C, 0x46]), "ELF-Programm (Linux/Unix-Executable)");
        assert_eq!(classify_magic(b"MZ\x90\x00"), "Windows-Programm (EXE/PE)");
        assert_eq!(classify_magic(&[0x50, 0x4B, 0x03, 0x04]), "ZIP-Archiv");
        assert_eq!(classify_magic(b"%PDF-1.7"), "PDF-Dokument");
    }

    #[test]
    fn unknown_shows_hex_bytes() {
        let kind = classify_magic(&[0xDE, 0xAD, 0xBE, 0xEF]);
        assert!(kind.starts_with("unbekanntes Format (Bytes: DE AD BE EF"), "{kind}");
        assert_eq!(classify_magic(&[]), "leere Datei");
    }
}
