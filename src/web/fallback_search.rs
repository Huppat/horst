//! Browserlose Ersatz-Websuche und -Seitenlesen.
//!
//! Der Hauptweg für web_search/read_url ist die CDP-Suche über einen echten Browser
//! (cdp_search.rs) — sie sieht JS-gerenderte Seiten und ist deutlich robuster gegen
//! Bot-Erkennung. Dieses Modul ist NUR der Fallback, wenn kein Browser gefunden wird
//! oder die CDP-Sitzung scheitert: eine einfache HTTP-Suche über lite.duckduckgo.com
//! plus ein simples Seiten-Lesen (HTML holen, Tags strippen).

use anyhow::{anyhow, Result};

use crate::web::cdp_search::SearchResult;

/// Browser-ähnlicher User-Agent — ohne ihn blocken viele Seiten sofort.
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";
const TIMEOUT_SECS: u64 = 15;
const MAX_RESULTS: usize = 8;

fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(TIMEOUT_SECS))
        .build()
        .map_err(|e| anyhow!("HTTP-Client konnte nicht erstellt werden: {e}"))
}

/// Browserlose Suche über lite.duckduckgo.com. Liefert höchstens `MAX_RESULTS` Treffer.
pub async fn search_fallback(query: &str) -> Result<Vec<SearchResult>> {
    let query = query.trim();
    if query.is_empty() {
        return Err(anyhow!("Suchanfrage ist leer"));
    }
    let url = format!("https://lite.duckduckgo.com/lite/?q={}", urlencoding::encode(query));
    let html = http_client()?.get(&url).send().await?.error_for_status()?.text().await?;

    let results = parse_ddg_lite(&html);
    if results.is_empty() {
        return Err(anyhow!("Ersatzsuche lieferte keine auswertbaren Treffer"));
    }
    Ok(results)
}

/// Browserloses Seiten-Lesen: HTML holen, Tags strippen, auf `max_words` Wörter kürzen.
pub async fn read_url_fallback(url: &str, max_words: usize) -> Result<String> {
    let resp = http_client()?.get(url).send().await?.error_for_status()?;
    let html = resp.text().await?;
    let text = html_to_text(&html);
    if text.trim().is_empty() {
        return Err(anyhow!("Seite lieferte keinen lesbaren Text (ohne Browser)"));
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() > max_words {
        Ok(format!("{} …[gekürzt auf {max_words} Wörter]", words[..max_words].join(" ")))
    } else {
        Ok(words.join(" "))
    }
}

/// Zieht Titel/URL/Snippet aus der lite.duckduckgo.com-HTML-Antwort. Bewusst tolerant
/// (einfache String-Suche statt HTML-Parser): Links tragen die Klasse result-link,
/// Snippets die Klasse result-snippet, gepaart in Dokument-Reihenfolge.
fn parse_ddg_lite(html: &str) -> Vec<SearchResult> {
    let links = extract_tagged(html, "result-link", "</a>");
    let snippets: Vec<String> = extract_tagged(html, "result-snippet", "</td>")
        .into_iter()
        .map(|(_, text)| text)
        .collect();

    links
        .into_iter()
        .zip(snippets.into_iter().chain(std::iter::repeat(String::new())))
        .filter_map(|((href, title), snippet)| {
            let url = resolve_ddg_redirect(&href)?;
            let title = title.trim().to_string();
            if title.is_empty() || !url.starts_with("http") {
                return None;
            }
            Some(SearchResult {
                engine: "DuckDuckGo (Fallback)".to_string(),
                title,
                url,
                snippet,
            })
        })
        .take(MAX_RESULTS)
        .collect()
}

/// Findet alle Elemente mit der gegebenen Klasse und liefert (href, sichtbarer Text).
/// Für Elemente ohne href (Snippets) bleibt href leer.
fn extract_tagged(html: &str, class_marker: &str, end_tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (pos, _) in html.match_indices(class_marker) {
        // Anfang des umschließenden Tags rückwärts suchen.
        let Some(tag_start) = html[..pos].rfind('<') else { continue };
        let Some(tag_end_rel) = html[pos..].find('>') else { continue };
        let tag = &html[tag_start..pos + tag_end_rel];
        let content_start = pos + tag_end_rel + 1;
        let Some(content_len) = html[content_start..].find(end_tag) else { continue };
        let inner = &html[content_start..content_start + content_len];

        let href = extract_attr(tag, "href").unwrap_or_default();
        out.push((href, html_to_text(inner)));
    }
    out
}

/// Liest ein Attribut aus einem Tag-Fragment — mit einfachen ODER doppelten Anführungszeichen.
fn extract_attr(tag: &str, name: &str) -> Option<String> {
    let marker = format!("{name}=");
    let start = tag.find(&marker)? + marker.len();
    let rest = &tag[start..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let inner = &rest[1..];
    let end = inner.find(quote)?;
    Some(inner[..end].to_string())
}

/// Löst DuckDuckGos Redirect-Links auf (//duckduckgo.com/l/?uddg=<url-encodiert>&...).
/// Direkte URLs kommen unverändert zurück.
fn resolve_ddg_redirect(href: &str) -> Option<String> {
    if let Some(idx) = href.find("uddg=") {
        let encoded = &href[idx + 5..];
        let encoded = encoded.split('&').next().unwrap_or(encoded);
        return urlencoding::decode(encoded).ok().map(|s| s.into_owned());
    }
    if href.is_empty() {
        return None;
    }
    Some(href.to_string())
}

/// Sehr einfache HTML→Text-Umwandlung: Script/Style-Blöcke raus, Tags raus,
/// Basis-Entities decodieren, Whitespace zusammenfassen.
fn html_to_text(html: &str) -> String {
    let without_blocks = strip_blocks(strip_blocks(html.to_string(), "script"), "style");

    let mut text = String::with_capacity(without_blocks.len() / 2);
    let mut in_tag = false;
    for c in without_blocks.chars() {
        match c {
            '<' => {
                in_tag = true;
                text.push(' '); // Tag-Grenzen als Wortgrenzen behandeln
            }
            '>' => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }

    let decoded = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Entfernt komplette <tag>…</tag>-Blöcke (case-insensitive auf den Tagnamen).
fn strip_blocks(mut html: String, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    loop {
        let lower = html.to_lowercase();
        let Some(start) = lower.find(&open) else { break };
        let Some(end_rel) = lower[start..].find(&close) else { break };
        html.replace_range(start..start + end_rel + close.len(), " ");
    }
    html
}

#[cfg(test)]
mod tests {
    use super::{html_to_text, parse_ddg_lite, resolve_ddg_redirect};

    const FIXTURE: &str = r#"
    <html><body><table>
      <tr><td>1.</td><td>
        <a rel="nofollow" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.rust-lang.org%2F&rut=abc" class='result-link'>Rust Programming <b>Language</b></a>
      </td></tr>
      <tr><td></td><td class='result-snippet'>A language empowering everyone to build reliable software.</td></tr>
      <tr><td>2.</td><td>
        <a rel="nofollow" href="https://doc.rust-lang.org/book/" class="result-link">The Rust Book</a>
      </td></tr>
      <tr><td></td><td class="result-snippet">Learn Rust &amp; more.</td></tr>
    </table></body></html>
    "#;

    #[test]
    fn parses_titles_urls_and_snippets() {
        let results = parse_ddg_lite(FIXTURE);
        assert_eq!(results.len(), 2);

        assert_eq!(results[0].title, "Rust Programming Language");
        assert_eq!(results[0].url, "https://www.rust-lang.org/");
        assert!(results[0].snippet.contains("reliable software"));

        assert_eq!(results[1].title, "The Rust Book");
        assert_eq!(results[1].url, "https://doc.rust-lang.org/book/");
        assert_eq!(results[1].snippet, "Learn Rust & more.");
    }

    #[test]
    fn resolves_redirect_and_passes_direct_urls() {
        assert_eq!(
            resolve_ddg_redirect("//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fseite&rut=x"),
            Some("https://example.com/seite".to_string())
        );
        assert_eq!(
            resolve_ddg_redirect("https://example.com/"),
            Some("https://example.com/".to_string())
        );
        assert_eq!(resolve_ddg_redirect(""), None);
    }

    #[test]
    fn html_to_text_strips_tags_scripts_and_entities() {
        let html = "<html><script>var x = 1;</script><style>p{}</style>\
            <p>Hallo &amp; <b>Welt</b></p></html>";
        assert_eq!(html_to_text(html), "Hallo & Welt");
    }

    #[test]
    fn empty_html_yields_no_results() {
        assert!(parse_ddg_lite("<html><body>nichts</body></html>").is_empty());
    }
}
