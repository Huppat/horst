/// Basis-Verzeichnis für Horsts persistente Backend-Daten (config.json, memory.json,
/// conversation.json). Bewusst getrennt von Electrons userData (~/.config/horst/) —
/// hier das XDG-Daten-Verzeichnis ~/.local/share/horst/.
pub fn data_dir() -> std::path::PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        return std::path::PathBuf::from(xdg).join("horst");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home".to_string());
    std::path::PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("horst")
}

/// Horst runtime configuration — passed to API/CDP/shell modules.
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// LLM API base URL (default: http://127.0.0.1:8080)
    pub api_base: String,
    /// API path for completions
    pub api_path: String,
    /// Optional OpenRouter or llama.cpp API key
    pub api_key: Option<String>,
    /// Model name override (None = server default)
    pub model: Option<String>,
    /// Sampling temperature
    pub temperature: Option<f32>,
    /// CDP operation timeout in seconds
    pub cdp_timeout_secs: u64,
    /// Allowed outbound URL prefixes (empty = allow all)
    pub whitelist: Vec<String>,
    /// Blocked outbound URL prefixes
    pub blacklist: Vec<String>,
    /// Enable extra debug logging
    pub debug: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            api_base: "http://127.0.0.1:8080".to_string(),
            api_path: "/v1/chat/completions".to_string(),
            api_key: None,
            model: None,
            temperature: None,
            cdp_timeout_secs: 30,
            whitelist: Vec::new(),
            blacklist: Vec::new(),
            debug: false,
        }
    }
}
