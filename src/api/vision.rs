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
                        "[Horst] 🔄 Vision: {name} ist kein direkt ladbares Bild — als {kind} erkannt, via ImageMagick nach PNG konvertiert und erneut gesendet."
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
    // Dieselbe Denk-Stufe wie die Chat-Anfragen — sonst beschreibt ein Seh-Modell das
    // Bild mit anderen Denkbudgets als alles, was der Runner sonst tut.
    let api_url = format!("{}{}", config.api_base, config.api_path);
    crate::api::client::apply_reasoning(&mut request, &api_url, &config.reasoning_effort);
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
                    eprintln!("[Horst] ⏳ Vision: {reason} — neuer Versuch …");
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

/// Baut, falls `text` mindestens einen `[Bild: pfad]`-Marker enthält (vom
/// Electron-Frontend beim Anhängen/Reinziehen erzeugt, siehe
/// `electron/renderer/app.js::fileMarker`), den multimodalen Content-Block
/// dafür — ein `text`-Block mit dem unveränderten Original-Text plus je ein
/// `image_url`-Block pro gefundenem Bild. `None`, wenn kein Marker vorkommt
/// oder keines der referenzierten Bilder lesbar ist (dann bleibt der Aufrufer
/// beim reinen Text — kein harter Fehler, das Modell kann den Marker-Text
/// notfalls weiterhin selbst über `view_image` auflösen).
pub(crate) fn build_inline_image_content(workspace: &Path, text: &str) -> Option<serde_json::Value> {
    let mut blocks: Vec<serde_json::Value> = vec![json!({ "type": "text", "text": text })];

    for path in extract_image_markers(text) {
        let local = file_uri_to_local_path(&path);
        let resolved = match resolve_workspace_path(workspace, &local) {
            Ok(p) => p,
            Err(error) => {
                eprintln!("[Horst] ⚠️ Vision-Inline: Bildpfad nicht auflösbar ({path}): {error}");
                continue;
            }
        };
        match data_url_from_file(&resolved) {
            Ok(data_url) => blocks.push(json!({
                "type": "image_url",
                "image_url": { "url": data_url }
            })),
            Err(error) => {
                eprintln!("[Horst] ⚠️ Vision-Inline: Bild nicht lesbar ({path}): {error}");
            }
        }
    }

    // Kein Bild tatsächlich eingebettet werden konnte → kein Override, Aufrufer
    // behält den reinen Text bei (identisch zum bisherigen Marker-Text-Verhalten).
    if blocks.len() == 1 {
        None
    } else {
        Some(serde_json::Value::Array(blocks))
    }
}

/// Extrahiert alle `[Bild: pfad]`-Marker aus einem Text (kann mehrfach vorkommen,
/// z.B. bei mehreren gleichzeitig reingezogenen Bildern).
fn extract_image_markers(text: &str) -> Vec<String> {
    const PREFIX: &str = "[Bild: ";
    let mut result = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(PREFIX) {
        let after_prefix = &rest[start + PREFIX.len()..];
        let Some(end) = after_prefix.find(']') else { break };
        let path = after_prefix[..end].trim();
        if !path.is_empty() {
            result.push(path.to_string());
        }
        rest = &after_prefix[end + 1..];
    }
    result
}

pub(crate) fn data_url_from_file(resolved: &Path) -> Result<String> {
    let bytes = std::fs::read(resolved)
        .with_context(|| format!("cannot read image {}", resolved.display()))?;
    if bytes.is_empty() {
        return Err(anyhow!("image file is empty: {}", resolved.display()));
    }
    let mime = mime_for_extension(resolved);
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{mime};base64,{encoded}"))
}

pub(crate) fn mime_for_extension(path: &Path) -> &'static str {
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
