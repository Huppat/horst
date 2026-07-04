/// Basis-Verzeichnis für Horstis persistente Backend-Daten (config.json, memory.json,
/// conversation.json) — Horstis Zuhause: ~/.local/share/horsti/. Bewusst getrennt von
/// Electrons userData (~/.config/horst/).
pub fn data_dir() -> std::path::PathBuf {
    xdg_data_base().join("horsti")
}

/// XDG-Daten-Basisverzeichnis (~/.local/share bzw. $XDG_DATA_HOME).
fn xdg_data_base() -> std::path::PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        return std::path::PathBuf::from(xdg);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home".to_string());
    std::path::PathBuf::from(home).join(".local").join("share")
}

/// Einmaliger Umzug ins neue Zuhause: ~/.local/share/horst → ~/.local/share/horsti.
/// Nimmt Gedächtnis, Verlauf, Config und Skills unverändert mit. Läuft nur, wenn das
/// alte Verzeichnis existiert und das neue noch nicht — sonst passiert nichts.
pub fn migrate_legacy_home() {
    let base = xdg_data_base();
    let old = base.join("horst");
    let new = base.join("horsti");
    if old.is_dir() && !new.exists() {
        match std::fs::rename(&old, &new) {
            Ok(()) => tracing::info!("Daten umgezogen: {} → {}", old.display(), new.display()),
            Err(e) => tracing::warn!("Umzug nach {} fehlgeschlagen: {e}", new.display()),
        }
    }
}

/// Legt das Startskript ~/bin/horsti an, das die installierte App startet — damit
/// `horsti` überall im Terminal funktioniert. Nur bei installierter Version (Electron-
/// Binary neben dem Backend gefunden); Dev-Builds überspringen das. Eine vom Nutzer
/// veränderte Datei ohne unseren Marker wird niemals überschrieben.
pub fn ensure_launcher() {
    const MARKER: &str = "Von Horsti verwaltet";
    // /opt/Horst/resources/horst → App-Binary /opt/Horst/horsti (relativ zum eigenen
    // Pfad aufgelöst, damit auch ein anderer Installationsort funktioniert).
    let Some(app) = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.parent()?.join("horsti")))
        .filter(|p| p.is_file())
    else {
        return;
    };
    let Ok(home) = std::env::var("HOME") else { return };
    let bin = std::path::PathBuf::from(home).join("bin");
    let script = bin.join("horsti");

    if script.exists() {
        match std::fs::read_to_string(&script) {
            Ok(s) if s.contains(MARKER) => {}
            _ => return, // fremde oder editierte Datei — nicht anfassen
        }
    }
    let content = format!(
        "#!/usr/bin/env bash\n# {MARKER} — wird bei Updates automatisch neu geschrieben.\nexec \"{}\" \"$@\"\n",
        app.display()
    );
    if std::fs::read_to_string(&script).map(|s| s == content).unwrap_or(false) {
        return; // schon aktuell
    }
    let _ = std::fs::create_dir_all(&bin);
    if std::fs::write(&script, content).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755));
        tracing::info!("Startskript angelegt: {}", script.display());
    }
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
