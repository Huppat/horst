// CDP_ONLY_NO_CURL_FALLBACK: Web research must use CDP. Do not fallback to curl/grep.
use anyhow::{anyhow, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio::time::sleep;
use tokio_tungstenite::{connect_async, tungstenite::Message, MaybeTlsStream, WebSocketStream};
use crate::web::cdp_config::CdpConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub engine: String,
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PageExtract {
    title: String,
    url: String,
    description: String,
    text: String,
}

#[derive(Debug, Clone, Copy)]
enum SearchEngine {
    Brave,
    DuckDuckGo,
    Startpage,
    Google,
}

impl SearchEngine {
    fn name(self) -> &'static str {
        match self {
            SearchEngine::Brave => "Brave",
            SearchEngine::DuckDuckGo => "DuckDuckGo",
            SearchEngine::Startpage => "Startpage",
            SearchEngine::Google => "Google",
        }
    }

    fn url(self, query: &str) -> String {
        let q = urlencoding::encode(query);
        match self {
            SearchEngine::Brave => format!("https://search.brave.com/search?q={}", q),
            SearchEngine::DuckDuckGo => format!("https://duckduckgo.com/?q={}", q),
            SearchEngine::Startpage => format!("https://www.startpage.com/sp/search?query={}", q),
            SearchEngine::Google => format!("https://www.google.com/search?q={}", q),
        }
    }
}

/// Sorgt dafür, dass `*session` einen laufenden Browser enthält — startet ihn nur,
/// wenn noch keiner offen ist. So bleibt ein Fenster über mehrere Aufrufe (Suche,
/// Seite lesen, Klick) hinweg offen, statt bei jedem Aufruf neu auf- und zuzugehen.
async fn ensure_session<'a>(
    session: &'a mut Option<BrowserSession>,
    workspace: &Path,
    debug: u8,
    cdp_config: &CdpConfig,
) -> Result<&'a mut BrowserSession> {
    if session.is_none() {
        *session = Some(BrowserSession::launch(workspace, debug, cdp_config).await?);
    }
    Ok(session.as_mut().expect("session was just ensured"))
}

pub async fn search_web(
    session: &mut Option<BrowserSession>,
    workspace: &Path,
    query: &str,
    engine: Option<&str>,
    debug: u8,
) -> Result<Vec<SearchResult>> {
    let cdp_config = CdpConfig::default();
    let query = query.trim();
    if query.is_empty() {
        return Err(anyhow!("web_search query is empty"));
    }

    if let Some(url) = normalize_direct_url(query) {
        if debug >= 1 {
            println!("[DEBUG:web] mode=direct_url input={} normalized={}", query, url);
        }
        let sess = ensure_session(session, workspace, debug, &cdp_config).await?;
        let run = sess.read_page_extract(&url, 12000, debug);
        let page = tokio::select! {
            res = run => res,
            _ = tokio::signal::ctrl_c() => {
                return Err(anyhow!("direct URL read cancelled by Ctrl+C"));
            }
        }?;
        let snippet = page_snippet(&page, 4000);
        if snippet.trim().is_empty() {
            return Err(anyhow!("direct URL opened but no readable page text was extracted: {}", page.url));
        }
        if debug >= 1 {
            println!(
                "[DEBUG:web] mode=direct_url final_url={} title_chars={} text_chars={} passed_chars={}",
                page.url,
                page.title.chars().count(),
                page.text.chars().count(),
                snippet.chars().count()
            );
        }
        return Ok(vec![SearchResult {
            engine: "DirectURL".to_string(),
            title: if page.title.trim().is_empty() { page.url.clone() } else { page.title.clone() },
            url: page.url.clone(),
            snippet,
        }]);
    }

    let engines = requested_engines(engine, &cdp_config);
    if debug >= 3 {
        println!(
            "[DEBUG:web] cdp timeout={}s max_exact_repeats={} search_order={}",
            cdp_config.timeout_secs,
            cdp_config.max_exact_repeats,
            cdp_config.search_order.join(",")
        );
    }
    let sess = ensure_session(session, workspace, debug, &cdp_config).await?;

    for current in engines {
        if debug >= 1 {
            println!("[DEBUG:web] engine={} query={}", current.name(), query);
        }

        let run = sess.search_engine(current, query, debug);
        let results = tokio::select! {
            res = run => res,
            _ = tokio::signal::ctrl_c() => {
                return Err(anyhow!("web_search cancelled by Ctrl+C"));
            }
        };

        match results {
            Ok(results) if !results.is_empty() => return Ok(results),
            Ok(_) => {
                if debug >= 1 {
                    println!("[DEBUG:web] {} returned 0 usable results; trying fallback", current.name());
                }
            }
            Err(err) => {
                if debug >= 1 {
                    eprintln!("[DEBUG:web] {} failed: {}", current.name(), err);
                }
            }
        }
    }

    Ok(Vec::new())
}


pub async fn read_url(
    session: &mut Option<BrowserSession>,
    workspace: &Path,
    url: &str,
    max_words: usize,
    debug: u8,
) -> Result<String> {
    let cdp_config = CdpConfig::default();
    let raw_url = url.trim();
    if raw_url.is_empty() {
        return Err(anyhow!("browser_read url is empty"));
    }
    let url = normalize_direct_url(raw_url)
        .ok_or_else(|| anyhow!("browser_read only supports direct http/https-like URLs: {}", raw_url))?;

    let max_words = max_words.min(10_000);

    if crate::web::pdf_read::is_probably_pdf_url(&url) {
        return crate::web::pdf_read::read_pdf_url(workspace, &url, max_words, debug).await;
    }

    let max_chars = max_words.saturating_mul(8).max(1);
    let sess = ensure_session(session, workspace, debug, &cdp_config).await?;
    let run = sess.read_page_url(&url, max_chars, debug);
    tokio::select! {
        res = run => res,
        _ = tokio::signal::ctrl_c() => {
            Err(anyhow!("browser_read cancelled by Ctrl+C"))
        }
    }
}

/// Klickt auf ein Element der aktuell offenen Seite (sichtbarer Text oder CSS-Selektor)
/// und liest danach den neuen Seiteninhalt aus. Erfordert eine bereits offene Seite
/// (über search_web/read_url) — es wird kein Browser dafür neu gestartet.
pub async fn click_link(
    session: &mut Option<BrowserSession>,
    target: &str,
    max_words: usize,
    debug: u8,
) -> Result<String> {
    let target = target.trim();
    if target.is_empty() {
        return Err(anyhow!("click_link target is empty"));
    }
    let sess = session
        .as_mut()
        .ok_or_else(|| anyhow!("keine Seite offen — erst web_search oder read_url aufrufen, bevor geklickt werden kann"))?;

    let max_chars = max_words.min(10_000).saturating_mul(8).max(1);
    let run = sess.click_element(target, debug);
    let page = tokio::select! {
        res = run => res,
        _ = tokio::signal::ctrl_c() => {
            return Err(anyhow!("click_link cancelled by Ctrl+C"));
        }
    }?;

    let mut text = serde_json::to_string_pretty(&page).unwrap_or_else(|_| page_snippet(&page, max_chars));
    if text.chars().count() > max_chars {
        text = text.chars().take(max_chars).collect::<String>();
        text.push('…');
    }
    Ok(text)
}


pub async fn download_image(workspace: &Path, source: &str, output_path: &str, debug: u8) -> Result<String> {
    let cdp_config = CdpConfig::default();
    let source = source.trim();
    let output_path = output_path.trim();

    if source.is_empty() {
        return Err(anyhow!("download_image source is empty"));
    }
    if output_path.is_empty() {
        return Err(anyhow!("download_image output_path is empty"));
    }

    let url = if let Some(url) = normalize_direct_url(source) {
        url
    } else {
        if debug >= 1 {
            println!("[DEBUG:web:image] source is not direct URL, searching image candidate: {}", source);
        }
        let mut session = BrowserSession::launch(workspace, debug, &cdp_config).await?;
        let found = tokio::time::timeout(
            Duration::from_secs(cdp_config.timeout_secs),
            session.find_image_candidate(source, debug),
        )
        .await
        .map_err(|_| anyhow!("image search timed out after {}s", cdp_config.timeout_secs))??;
        found
    };

    if debug >= 1 {
        println!("[DEBUG:web:image] downloading {} -> {}", url, output_path);
    }

    let dest = resolve_workspace_output_path(workspace, output_path)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(cdp_config.timeout_secs))
        .user_agent("Mozilla/5.0 HorstBot/1.0")
        .build()?;

    let resp = client.get(&url).send().await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(anyhow!("image download failed: HTTP {}", status));
    }

    let content_type = resp.headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let bytes = resp.bytes().await?;
    if bytes.is_empty() {
        return Err(anyhow!("image download returned empty body"));
    }

    std::fs::write(&dest, &bytes)?;

    Ok(format!(
        "Bild gespeichert: {} ({} bytes, content-type={})",
        dest.display(),
        bytes.len(),
        content_type
    ))
}

fn resolve_workspace_output_path(workspace: &Path, output_path: &str) -> Result<PathBuf> {
    let raw = PathBuf::from(output_path);
    if raw.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(anyhow!("download_image output path must not contain '..': {}", output_path));
    }

    Ok(if raw.is_absolute() { raw } else { workspace.join(raw) })
}



fn normalize_direct_url(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_matches(&['"', '\'', '<', '>'][..]);
    if trimmed.is_empty() || trimmed.split_whitespace().count() != 1 {
        return None;
    }

    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }

    if trimmed.starts_with("localhost")
        || trimmed.starts_with("127.0.0.1")
        || trimmed.starts_with("0.0.0.0")
        || trimmed.starts_with("[::1]")
    {
        return Some(format!("http://{}", trimmed));
    }

    if trimmed.starts_with("www.") || looks_like_domain_or_host(trimmed) {
        return Some(format!("https://{}", trimmed));
    }

    None
}

fn looks_like_domain_or_host(value: &str) -> bool {
    if value.contains('@') || value.contains('/') && value.starts_with('/') {
        return false;
    }
    let host = value
        .split('/')
        .next()
        .unwrap_or(value)
        .split('?')
        .next()
        .unwrap_or(value)
        .split('#')
        .next()
        .unwrap_or(value)
        .split(':')
        .next()
        .unwrap_or(value);

    host.contains('.')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        && host.split('.').all(|part| !part.is_empty())
}

fn page_snippet(page: &PageExtract, max_chars: usize) -> String {
    let mut snippet = String::new();
    if !page.description.trim().is_empty() {
        snippet.push_str(page.description.trim());
        snippet.push_str("\n\n");
    }
    snippet.push_str(page.text.trim());
    if snippet.chars().count() > max_chars {
        snippet = snippet.chars().take(max_chars).collect::<String>();
        snippet.push('…');
    }
    snippet
}

fn requested_engines(engine: Option<&str>, config: &CdpConfig) -> Vec<SearchEngine> {
    let parse = |name: &str| -> Option<SearchEngine> {
        match name.trim().to_ascii_lowercase().as_str() {
            "brave" => Some(SearchEngine::Brave),
            "duckduckgo" | "ddg" => Some(SearchEngine::DuckDuckGo),
            "startpage" => Some(SearchEngine::Startpage),
            "google" => Some(SearchEngine::Google),
            _ => None,
        }
    };

    let requested = engine.unwrap_or("auto").trim().to_ascii_lowercase();
    if requested != "auto" {
        if let Some(engine) = parse(&requested) {
            return vec![engine];
        }
    }

    let mut engines: Vec<SearchEngine> = config
        .search_order
        .iter()
        .filter_map(|name| parse(name))
        .collect();

    if engines.is_empty() {
        engines = vec![SearchEngine::Brave, SearchEngine::DuckDuckGo, SearchEngine::Startpage, SearchEngine::Google];
    }

    engines
}

pub(crate) struct BrowserSession {
    child: Child,
    cdp: CdpClient,
    port: u16,
    target_id: Option<String>,
    profile_dir: std::path::PathBuf,
}

#[derive(Debug, Clone)]
struct PageTarget {
    id: String,
    websocket_url: String,
}


const EXTRACT_PAGE_TEXT_JS: &str = r##"(() => {
  const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
  const title = clean(document.title);
  const url = location.href;
  const meta = Array.from(document.querySelectorAll('meta[name="description"], meta[property="og:description"]'))
    .map(m => clean(m.getAttribute("content")))
    .filter(Boolean)
    .slice(0, 2)
    .join(" ");

  const selectors = [
    "main",
    "article",
    "[role=main]",
    ".markdown-body",
    ".content",
    "#content",
    "body"
  ];

  let best = "";
  for (const selector of selectors) {
    const el = document.querySelector(selector);
    if (!el) continue;
    const text = clean(el.innerText || el.textContent);
    if (text.length > best.length) best = text;
  }

  return JSON.stringify({ title, url, description: meta, text: best });
})()"##;

impl BrowserSession {
    async fn launch(workspace: &Path, debug: u8, cdp_config: &CdpConfig) -> Result<Self> {
        let exe = find_browser_executable().ok_or_else(|| anyhow!("No Brave/Chromium/Chrome executable found in PATH"))?;
        let port = free_local_port()?;
        // Use a unique throw-away profile per CDP session.  Reusing the same
        // Chromium profile can make a new process hand off URLs to an already
        // running browser instance; then the requested remote-debugging port has
        // no page targets and the user only sees extra about:blank tabs.
        let profile_dir = workspace.join("tmp").join(format!(
            "horst-cdp-profile-{}-{}",
            port,
            unique_session_id()
        ));
        std::fs::create_dir_all(&profile_dir).context("create CDP profile dir")?;

        if debug >= 1 {
            println!("[DEBUG:web] launching browser={} cdp_port={} profile={}", exe, port, profile_dir.display());
        }

        let child = build_browser_command(&exe, port, &profile_dir, cdp_config.headless)
            .spawn()
            .with_context(|| format!("start browser executable '{}'", exe))?;

        let target = wait_for_page_cdp(port, cdp_config.timeout_secs, debug).await?;
        if debug >= 2 {
            println!("[DEBUG:web] page_target={} page_cdp_ws={}", target.id, target.websocket_url);
        }
        let mut cdp = CdpClient::connect(&target.websocket_url).await?;
        cdp.call("Page.enable", json!({})).await?;
        cdp.call("Runtime.enable", json!({})).await?;

        Ok(Self { child, cdp, port, target_id: Some(target.id), profile_dir })
    }

    async fn read_page_url(&mut self, url: &str, max_chars: usize, debug: u8) -> Result<String> {
        let page = self.read_page_extract(url, max_chars, debug).await?;
        let mut text = serde_json::to_string_pretty(&page).unwrap_or_else(|_| page_snippet(&page, max_chars));
        if text.chars().count() > max_chars {
            text = text.chars().take(max_chars).collect::<String>();
            text.push('…');
        }
        Ok(text)
    }

    async fn read_page_extract(&mut self, url: &str, max_chars: usize, debug: u8) -> Result<PageExtract> {
        if debug >= 1 {
            println!("[DEBUG:web] mode=browser_read navigate_url={}", url);
        }

        self.cdp.call("Page.navigate", json!({ "url": url })).await?;
        sleep(Duration::from_millis(2200)).await;

        // Cookie-Banner / Overlays wegklicken, kurz warten damit die Seite reagiert.
        let dismissed = self.evaluate_string(DISMISS_OVERLAYS_JS).await.unwrap_or_default();
        if dismissed != "0" && !dismissed.is_empty() {
            sleep(Duration::from_millis(400)).await;
        }

        let blocked = self.evaluate_string(BLOCK_DETECT_JS).await.unwrap_or_default();
        if blocked == "blocked" {
            return Err(anyhow!("page challenge/captcha detected"));
        }

        let raw = self.evaluate_string(EXTRACT_PAGE_TEXT_JS).await?;
        let mut page: PageExtract = serde_json::from_str(&raw)
            .with_context(|| format!("parse extracted page JSON from {}", url))?;
        if page.url.trim().is_empty() {
            page.url = url.to_string();
        }
        let original_text_chars = page.text.chars().count();
        if original_text_chars > max_chars {
            page.text = page.text.chars().take(max_chars).collect::<String>();
            page.text.push('…');
        }

        if debug >= 1 {
            println!(
                "[DEBUG:web] mode=browser_read final_url={} title='{}' extracted_text_chars={} passed_text_chars={}",
                page.url,
                page.title.chars().take(120).collect::<String>(),
                original_text_chars,
                page.text.chars().count()
            );
        }

        if page.text.trim().is_empty() && page.description.trim().is_empty() {
            return Err(anyhow!("page opened but no readable text was extracted: {}", page.url));
        }

        Ok(page)
    }

    async fn search_engine(&mut self, engine: SearchEngine, query: &str, debug: u8) -> Result<Vec<SearchResult>> {
        let url = engine.url(query);
        if debug >= 2 {
            println!("[DEBUG:web] navigating to {}", url);
        }

        self.cdp.call("Page.navigate", json!({ "url": url })).await?;
        sleep(Duration::from_millis(2600)).await;

        let dismissed = self.evaluate_string(DISMISS_OVERLAYS_JS).await.unwrap_or_default();
        if dismissed != "0" && !dismissed.is_empty() {
            sleep(Duration::from_millis(400)).await;
        }

        let blocked = self.evaluate_string(BLOCK_DETECT_JS).await.unwrap_or_default();
        if blocked == "blocked" {
            return Err(anyhow!("search engine challenge/captcha detected"));
        }

        let raw = self.evaluate_string(EXTRACT_RESULTS_JS).await?;
        let mut results: Vec<SearchResult> = serde_json::from_str(&raw).unwrap_or_default();
        for result in &mut results {
            result.engine = engine.name().to_string();
        }
        results.dedup_by(|a, b| a.url == b.url);
        results.truncate(10);

        if debug >= 1 {
            println!("[DEBUG:web] {} usable results={}", engine.name(), results.len());
        }

        Ok(results)
    }

    async fn find_image_candidate(&mut self, query: &str, debug: u8) -> Result<String> {
        let search_url = format!("https://duckduckgo.com/?q={}&iax=images&ia=images", urlencoding::encode(query));
        if debug >= 2 {
            println!("[DEBUG:web:image] navigating to {}", search_url);
        }

        self.cdp.call("Page.navigate", json!({ "url": search_url })).await?;
        sleep(Duration::from_millis(2600)).await;

        let blocked = self.evaluate_string(BLOCK_DETECT_JS).await.unwrap_or_default();
        if blocked == "blocked" {
            return Err(anyhow!("image search challenge/captcha detected"));
        }

        let raw = self.evaluate_string(EXTRACT_IMAGE_URLS_JS).await?;
        let urls: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();

        urls.into_iter()
            .find(|url| url.starts_with("http://") || url.starts_with("https://"))
            .ok_or_else(|| anyhow!("no downloadable image candidate found for query '{}'", query))
    }

    /// Sucht ein Element per CSS-Selektor oder sichtbarem Text, klickt es per JS an.
    /// Wenn sich danach nichts an der URL ändert (Klick ohne erkennbare Wirkung),
    /// wird zur Sicherheit zusätzlich ein echter Maus-Klick auf die Koordinaten des
    /// Elements ausgelöst — für Seiten, die synthetische JS-Klicks ignorieren.
    async fn click_element(&mut self, target: &str, debug: u8) -> Result<PageExtract> {
        if debug >= 1 {
            println!("[DEBUG:web] mode=click_element target={}", target);
        }

        let target_json = serde_json::to_string(target)?;
        let locate_expr = format!(
            r##"(() => {{
  const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
  const target = {target_json};
  let el = null;
  try {{ el = document.querySelector(target); }} catch (_) {{ el = null; }}
  if (!el) {{
    const needle = target.toLowerCase();
    const candidates = Array.from(document.querySelectorAll('a, button, [role="button"], input[type="submit"]'));
    el = candidates.find(c => c.offsetParent && clean(c.innerText || c.value || c.getAttribute('aria-label') || '').toLowerCase().includes(needle));
  }}
  if (!el) return JSON.stringify({{ found: false }});
  el.scrollIntoView({{ block: "center" }});
  const rect = el.getBoundingClientRect();
  const hrefBefore = location.href;
  el.click();
  return JSON.stringify({{
    found: true,
    hrefBefore,
    x: rect.left + rect.width / 2,
    y: rect.top + rect.height / 2,
    label: clean(el.innerText || el.value || el.getAttribute('aria-label') || '')
  }});
}})()"##
        );

        #[derive(Deserialize)]
        struct ClickInfo {
            found: bool,
            #[serde(default)]
            #[serde(rename = "hrefBefore")]
            href_before: String,
            #[serde(default)]
            x: f64,
            #[serde(default)]
            y: f64,
            #[serde(default)]
            label: String,
        }

        let raw = self.evaluate_string(&locate_expr).await?;
        let info: ClickInfo = serde_json::from_str(&raw)
            .with_context(|| format!("parse click_element JSON: {}", raw))?;
        if !info.found {
            return Err(anyhow!("kein anklickbares Element gefunden für '{}'", target));
        }
        if debug >= 1 {
            println!("[DEBUG:web] click_element matched label='{}' at ({}, {})", info.label, info.x, info.y);
        }

        sleep(Duration::from_millis(1400)).await;
        let href_after = self.evaluate_string("location.href").await.unwrap_or_default();

        if href_after == info.href_before {
            if debug >= 1 {
                println!("[DEBUG:web] JS-Klick ohne erkennbare Wirkung — echter Maus-Klick als Fallback");
            }
            let _ = self.cdp.call("Input.dispatchMouseEvent", json!({
                "type": "mouseMoved", "x": info.x, "y": info.y
            })).await;
            let _ = self.cdp.call("Input.dispatchMouseEvent", json!({
                "type": "mousePressed", "x": info.x, "y": info.y, "button": "left", "clickCount": 1
            })).await;
            let _ = self.cdp.call("Input.dispatchMouseEvent", json!({
                "type": "mouseReleased", "x": info.x, "y": info.y, "button": "left", "clickCount": 1
            })).await;
            sleep(Duration::from_millis(1400)).await;
        }

        let dismissed = self.evaluate_string(DISMISS_OVERLAYS_JS).await.unwrap_or_default();
        if dismissed != "0" && !dismissed.is_empty() {
            sleep(Duration::from_millis(400)).await;
        }

        let blocked = self.evaluate_string(BLOCK_DETECT_JS).await.unwrap_or_default();
        if blocked == "blocked" {
            return Err(anyhow!("page challenge/captcha detected after click"));
        }

        let raw_page = self.evaluate_string(EXTRACT_PAGE_TEXT_JS).await?;
        let page: PageExtract = serde_json::from_str(&raw_page)
            .with_context(|| format!("parse extracted page JSON after click on '{}'", target))?;

        if page.text.trim().is_empty() && page.description.trim().is_empty() {
            return Err(anyhow!("nach dem Klick auf '{}' wurde kein lesbarer Text gefunden", target));
        }

        Ok(page)
    }

    async fn evaluate_string(&mut self, expression: &str) -> Result<String> {
        let value = self.cdp.call("Runtime.evaluate", json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": true
        })).await?;

        value
            .pointer("/result/result/value")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .ok_or_else(|| anyhow!("CDP Runtime.evaluate did not return a string value: {}", value))
    }
}

impl Drop for BrowserSession {
    fn drop(&mut self) {
        if let Some(target_id) = self.target_id.take() {
            close_target_sync(self.port, &target_id);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile_dir);
    }
}

type CdpSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct CdpClient {
    socket: CdpSocket,
    next_id: u64,
}

impl CdpClient {
    async fn connect(websocket_url: &str) -> Result<Self> {
        let (socket, _) = connect_async(websocket_url).await.context("connect CDP websocket")?;
        Ok(Self { socket, next_id: 1 })
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;

        let msg = json!({
            "id": id,
            "method": method,
            "params": params
        });

        self.socket.send(Message::Text(msg.to_string())).await?;

        while let Some(frame) = self.socket.next().await {
            let frame = frame?;
            if !frame.is_text() {
                continue;
            }
            let value: Value = serde_json::from_str(frame.to_text()?)?;
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(error) = value.get("error") {
                    return Err(anyhow!("CDP {} failed: {}", method, error));
                }
                return Ok(value);
            }
        }

        Err(anyhow!("CDP socket closed while waiting for {}", method))
    }
}

async fn wait_for_page_cdp(port: u16, timeout_secs: u64, debug: u8) -> Result<PageTarget> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;

    let attempts = (timeout_secs.max(1) * 10) as usize;
    for attempt in 0..attempts {
        // Prefer the tab created at browser startup.  Creating a new target first
        // was the source of the visible about:blank tab spam.
        if let Some(ws) = first_page_target(&client, port).await {
            return Ok(ws);
        }

        // Only create a page after DevTools is reachable and no page target was
        // exposed yet.  Some Chromium builds start with no tab in headless/new
        // modes; this is the fallback, not the normal path.
        if attempt >= 5 {
            if let Some(ws) = create_page_target(&client, port).await {
                return Ok(ws);
            }
        }

        if debug >= 3 && attempt % 10 == 0 {
            println!("[DEBUG:web] waiting for page CDP target on port {}", port);
        }
        sleep(Duration::from_millis(100)).await;
    }

    Err(anyhow!("browser did not expose a page CDP endpoint on port {}", port))
}

async fn create_page_target(client: &reqwest::Client, port: u16) -> Option<PageTarget> {
    // Chromium's /json/new endpoint is historically a PUT endpoint, while some
    // variants still accept GET. Try both, but only as fallback.
    let url = format!("http://127.0.0.1:{}/json/new?{}", port, urlencoding::encode("about:blank"));

    let Ok(resp) = client.put(&url).send().await else { return None; };
    if resp.status().is_success() {
        if let Ok(value) = resp.json::<Value>().await {
            if is_page_like_target(&value) {
                if let Some(target) = page_target_from_value(&value) {
                    return Some(target);
                }
            }
        }
    }

    let Ok(resp) = client.get(&url).send().await else { return None; };
    if !resp.status().is_success() {
        return None;
    }
    let Ok(value) = resp.json::<Value>().await else { return None; };
    if is_page_like_target(&value) {
        return page_target_from_value(&value);
    }

    None
}

async fn first_page_target(client: &reqwest::Client, port: u16) -> Option<PageTarget> {
    let url = format!("http://127.0.0.1:{}/json/list", port);
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }

    let value = resp.json::<Value>().await.ok()?;
    value
        .as_array()?
        .iter()
        .find(|target| is_page_like_target(target))
        .and_then(page_target_from_value)
}

fn page_target_from_value(target: &Value) -> Option<PageTarget> {
    if !is_page_like_target(target) {
        return None;
    }

    let id = target.get("id").and_then(Value::as_str)?.to_string();
    let websocket_url = target.get("webSocketDebuggerUrl").and_then(Value::as_str)?.to_string();
    Some(PageTarget { id, websocket_url })
}

fn close_target_sync(port: u16, target_id: &str) {
    use std::io::{Read, Write};
    use std::net::TcpStream as StdTcpStream;

    let path = format!("/json/close/{}", target_id);
    if let Ok(mut stream) = StdTcpStream::connect(("127.0.0.1", port)) {
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            path, port
        );
        let _ = stream.write_all(request.as_bytes());
        let mut sink = [0_u8; 256];
        let _ = stream.read(&mut sink);
    }
}

fn is_page_like_target(target: &Value) -> bool {
    matches!(
        target.get("type").and_then(Value::as_str),
        Some("page") | Some("webview") | Some("iframe")
    ) && target.get("webSocketDebuggerUrl").and_then(Value::as_str).is_some()
}


pub(crate) fn unique_session_id() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub(crate) fn free_local_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

// Build the browser launch command shared by the self-managed search sessions and
// the persistent `browser_cdp` session, so the DevTools flags stay in one place.
pub(crate) fn build_browser_command(
    exe: &str,
    port: u16,
    profile_dir: &Path,
    headless: bool,
) -> Command {
    let mut command = Command::new(exe);
    command
        .arg(format!("--remote-debugging-port={}", port))
        .arg("--remote-debugging-address=127.0.0.1")
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-background-networking")
        .arg("--disable-sync")
        .arg("--disable-extensions")
        .arg("--disable-popup-blocking")
        // Kein GPU-Speicher fürs Text-Auslesen: auf Systemen, deren VRAM schon vom
        // LLM-Server belegt ist, trieb der Browser-Start sonst den NVIDIA-Treiber in
        // ein Out-of-Memory und riss die ganze Desktop-Sitzung mit (Kernel-Log
        // 2026-07-03, NV_ERR_NO_MEMORY beim Fusion-360-Installations-Task).
        .arg("--disable-gpu")
        .arg("--new-window");

    if headless {
        command.arg("--headless=new");
    }

    command
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    command
}

pub(crate) fn find_browser_executable() -> Option<String> {
    let candidates = [
        "brave-browser",
        "brave",
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
    ];

    candidates
        .iter()
        .find(|candidate| command_exists(candidate))
        .map(|value| value.to_string())
}

fn command_exists(command: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {} >/dev/null 2>&1", command))
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Klickt Cookie-Banner, DSGVO-Dialoge und andere Overlays automatisch weg.
/// Sucht nach bekannten Schaltflächen-Texten und data-Attributen; gibt die
/// Anzahl der weggeklickten Elemente zurück (als String, für evaluate_string).
const DISMISS_OVERLAYS_JS: &str = r##"(() => {
  const ACCEPT_PATTERNS = [
    /^(akzeptieren|alle akzeptieren|zustimmen|einverstanden|ok|okay|verstanden|weiter|schließen|close|accept|accept all|agree|got it|i agree|allow|allow all|allow cookies|consent|continue|dismiss|yes|ja)/i
  ];
  const REJECT_PATTERNS = [
    /^(ablehnen|alle ablehnen|nur notwendige|notwendige cookies|nein|no|reject|reject all|decline|refuse|necessary only|essential only)/i
  ];

  // Bevorzuge "Ablehnen" über "Akzeptieren" (datenschutzfreundlicher).
  const patterns = [...REJECT_PATTERNS, ...ACCEPT_PATTERNS];

  // Bekannte Selektoren für Cookie-Banner-Container.
  const OVERLAY_SELECTORS = [
    "[id*='cookie']", "[id*='consent']", "[id*='gdpr']", "[id*='privacy']",
    "[id*='banner']", "[id*='popup']", "[id*='notice']", "[id*='overlay']",
    "[class*='cookie']", "[class*='consent']", "[class*='gdpr']",
    "[class*='privacy']", "[class*='banner']", "[class*='popup']",
    "[class*='notice']", "[class*='overlay']", "[class*='modal']",
    "[data-cookiebanner]", "[data-consent]", "[data-privacy]",
    "dialog", "#onetrust-banner-sdk", "#CybotCookiebotDialog",
    ".fc-consent-root", ".sp-message-container", ".qc-cmp2-container",
    "[aria-label*='cookie' i]", "[aria-label*='consent' i]",
    "[role='dialog']", "[role='alertdialog']"
  ];

  let clicked = 0;

  // 1. Buttons in bekannten Overlay-Containern klicken.
  for (const sel of OVERLAY_SELECTORS) {
    for (const container of Array.from(document.querySelectorAll(sel))) {
      if (!container.offsetParent && container.tagName !== 'DIALOG') continue; // unsichtbar
      for (const pattern of patterns) {
        for (const el of Array.from(container.querySelectorAll('button, a, [role="button"], input[type="submit"]'))) {
          const label = (el.innerText || el.value || el.getAttribute('aria-label') || '').trim();
          if (pattern.test(label)) {
            el.click();
            clicked++;
            break;
          }
        }
        if (clicked > 0) break;
      }
      if (clicked > 0) break;
    }
    if (clicked > 0) break;
  }

  // 2. Falls nichts gefunden: alle sichtbaren Buttons/Links global durchsuchen.
  if (clicked === 0) {
    for (const pattern of patterns) {
      for (const el of Array.from(document.querySelectorAll('button, a, [role="button"], input[type="submit"]'))) {
        if (!el.offsetParent) continue;
        const label = (el.innerText || el.value || el.getAttribute('aria-label') || '').trim();
        if (pattern.test(label)) {
          el.click();
          clicked++;
          break;
        }
      }
      if (clicked > 0) break;
    }
  }

  return String(clicked);
})()\"##;

const BLOCK_DETECT_JS: &str = r#"(() => {
  const text = document.body ? document.body.innerText.toLowerCase() : "";
  if (text.includes("captcha") || text.includes("unusual traffic") || text.includes("verify you are human") || text.includes("are you a robot")) {
    return "blocked";
  }
  return "ok";
})()"#;

const EXTRACT_RESULTS_JS: &str = r#"(() => {
  const blockedHosts = [
    location.hostname,
    "accounts.google.com",
    "policies.google.com",
    "support.google.com",
    "www.google.com/preferences"
  ];
  const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
  const seen = new Set();
  const out = [];

  for (const a of Array.from(document.querySelectorAll("a[href]"))) {
    const title = clean(a.innerText || a.textContent);
    let href = a.href || "";
    if (!title || title.length < 3 || !href.startsWith("http")) continue;
    if (href.startsWith("javascript:")) continue;
    try {
      const u = new URL(href);
      if (blockedHosts.some(h => h && u.hostname === h)) continue;
      if (u.hostname.endsWith("google.com") && u.pathname.startsWith("/search")) continue;
      if (u.hostname.endsWith("brave.com") && !u.hostname.includes("search.brave.com")) continue;
      if (seen.has(u.href)) continue;
      seen.add(u.href);
    } catch (_) { continue; }

    const container = a.closest("article, .result, .g, .web-result, [data-testid], li, div");
    const snippet = clean(container ? container.innerText : "").slice(0, 320);
    out.push({ engine: "", title, url: href, snippet });
    if (out.length >= 12) break;
  }

  return JSON.stringify(out);
})()"#;


const EXTRACT_IMAGE_URLS_JS: &str = r#"(() => {
  const cleanUrl = (value) => {
    if (!value) return "";
    try {
      if (value.startsWith("//")) return "https:" + value;
      if (value.startsWith("http://") || value.startsWith("https://")) return value;
      return new URL(value, location.href).href;
    } catch (_) {
      return "";
    }
  };

  const out = [];
  const seen = new Set();

  for (const img of Array.from(document.querySelectorAll("img"))) {
    const candidates = [
      img.currentSrc,
      img.src,
      img.getAttribute("data-src"),
      img.getAttribute("data-iurl"),
      img.getAttribute("data-original"),
    ];

    for (const candidate of candidates) {
      const url = cleanUrl(candidate);
      if (!url || seen.has(url)) continue;
      if (url.startsWith("data:")) continue;
      if (url.includes("logo") || url.includes("favicon")) continue;
      seen.add(url);
      out.push(url);
      break;
    }

    if (out.length >= 20) break;
  }

  for (const a of Array.from(document.querySelectorAll("a[href]"))) {
    const href = cleanUrl(a.href);
    if (!href || seen.has(href)) continue;
    if (/\.(jpg|jpeg|png|webp|gif)(\?|$)/i.test(href)) {
      seen.add(href);
      out.push(href);
    }
    if (out.length >= 20) break;
  }

  return JSON.stringify(out);
})()"#;
