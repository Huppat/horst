#[derive(Debug, Clone)]
pub struct CdpConfig {
    pub headless: bool,
    pub timeout_secs: u64,
    pub max_exact_repeats: usize,
    pub search_order: Vec<String>,
}

impl Default for CdpConfig {
    fn default() -> Self {
        Self {
            // Standard: sichtbares Browserfenster. Headless wird von Suchmaschinen
            // (v.a. Brave) oft mit Bot-Checks geblockt. Mit HORST_CDP_HEADLESS=1
            // lässt sich ein unsichtbares Fenster erzwingen.
            headless: std::env::var("HORST_CDP_HEADLESS")
                .map(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
                .unwrap_or(false),
            timeout_secs: std::env::var("HORST_CDP_TIMEOUT")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(30),
            max_exact_repeats: std::env::var("HORST_MAX_EXACT_REPEATS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(5),
            search_order: std::env::var("HORST_CDP_SEARCH_ORDER")
                .ok()
                .map(|value| {
                    value
                        .split(',')
                        .map(|part| part.trim().to_ascii_lowercase())
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                })
                .filter(|items| !items.is_empty())
                .unwrap_or_else(|| vec![
                    "brave".to_string(),
                    "duckduckgo".to_string(),
                    "startpage".to_string(),
                    "google".to_string(),
                ]),
        }
    }
}
