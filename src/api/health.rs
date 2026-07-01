use anyhow::{anyhow, Result};
use reqwest::Client;

use crate::net::NetworkPolicy;

/// Prüft, ob der LLM-Server erreichbar ist. Nutzt /health (llama.cpp-nativ),
/// nicht den Chat-Endpoint — ein GET auf /v1/chat/completions würde 415 liefern.
pub async fn check(api_base: &str, network_policy: &NetworkPolicy) -> Result<String> {
    // api_base ist z.B. "http://127.0.0.1:8080/v1/chat/completions" — den Pfad
    // abschneiden und /health anhängen.
    let base = base_url(api_base);
    let health_url = format!("{base}/health");
    network_policy.check(&health_url)?;

    let client = Client::new();
    let resp = client.get(&health_url).send().await?;
    let status = resp.status();
    if status.is_success() {
        Ok(status.to_string())
    } else {
        Err(anyhow!("{status}"))
    }
}

fn base_url(url: &str) -> String {
    // Alles bis zur ersten "/" nach "://" + Host:Port behalten.
    if let Some(rest) = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://")) {
        let scheme = if url.starts_with("https://") { "https" } else { "http" };
        let host_port = rest.split('/').next().unwrap_or(rest);
        return format!("{scheme}://{host_port}");
    }
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::base_url;

    #[test]
    fn strips_path_from_api_base() {
        assert_eq!(base_url("http://127.0.0.1:8080/v1/chat/completions"), "http://127.0.0.1:8080");
        assert_eq!(base_url("https://api.example.com/v1/chat/completions"), "https://api.example.com");
        assert_eq!(base_url("http://127.0.0.1:8080"), "http://127.0.0.1:8080");
    }
}
