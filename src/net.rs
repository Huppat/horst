use anyhow::{anyhow, Result};
use reqwest::Url;

#[derive(Debug, Clone, Default)]
pub struct NetworkPolicy {
    whitelist: Vec<String>,
    blacklist: Vec<String>,
}

impl NetworkPolicy {
    pub fn new(whitelist: Vec<String>, blacklist: Vec<String>) -> Self {
        Self {
            whitelist: clean_entries(whitelist),
            blacklist: clean_entries(blacklist),
        }
    }

    pub fn check(&self, url: &str) -> Result<()> {
        let parsed = Url::parse(url).map_err(|e| anyhow!("invalid URL '{}': {}", url, e))?;
        let host = parsed.host_str().unwrap_or_default();
        let normalized_url = url.to_ascii_lowercase();
        let normalized_host = host.to_ascii_lowercase();

        if matches_any(&normalized_url, &normalized_host, &self.blacklist) {
            return Err(anyhow!("network request blocked by blacklist: {}", url));
        }

        if self.whitelist.is_empty() || is_local_host(&normalized_host) {
            return Ok(());
        }

        if matches_any(&normalized_url, &normalized_host, &self.whitelist) {
            return Ok(());
        }

        Err(anyhow!("network request not in whitelist: {}", url))
    }
}

fn clean_entries(entries: Vec<String>) -> Vec<String> {
    entries
        .into_iter()
        .flat_map(|entry| {
            entry
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase())
                .collect::<Vec<_>>()
        })
        .collect()
}

fn matches_any(url: &str, host: &str, entries: &[String]) -> bool {
    entries.iter().any(|entry| {
        if let Ok(parsed) = Url::parse(entry) {
            let entry_host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
            !entry_host.is_empty() && host == entry_host
        } else {
            host == entry.as_str()
                || host.ends_with(&format!(".{}", entry))
                || url.contains(entry)
        }
    })
}

fn is_local_host(host: &str) -> bool {
    host == "localhost"
        || host == "127.0.0.1"
        || host == "::1"
        || host.starts_with("127.")
}
