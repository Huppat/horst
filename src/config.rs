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

/// Legt beim ERSTEN Start einen Starter auf dem Schreibtisch an (Kopie der vom Paket
/// installierten .desktop-Datei). Eine Merkdatei sorgt dafür, dass das nur einmal
/// passiert — löscht der Nutzer das Icon bewusst, kommt es nicht wieder.
pub fn ensure_desktop_starter() {
    let marker = data_dir().join(".desktop_starter_created");
    if marker.exists() {
        return;
    }
    // Die Paket-.desktop-Datei finden — Name kann je nach Build variieren.
    let source = ["/usr/share/applications/horsti.desktop",
                  "/usr/share/applications/horst.desktop"]
        .iter()
        .map(std::path::Path::new)
        .find(|p| p.is_file());
    let Some(source) = source else {
        tracing::info!("Kein Schreibtisch-Starter: Paket-.desktop-Datei nicht gefunden (Dev-Build?)");
        return; // Marker NICHT setzen — beim nächsten Start erneut versuchen
    };
    let Some(desktop_dir) = desktop_dir() else {
        tracing::warn!("Kein Schreibtisch-Starter: Schreibtisch-Verzeichnis nicht gefunden");
        return; // Marker NICHT setzen
    };
    let target = desktop_dir.join("Horsti.desktop");

    let created = if target.exists() {
        true // schon da (z.B. von Hand angelegt) — zählt als erledigt
    } else {
        match std::fs::copy(source, &target) {
            Ok(_) => {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755));
                // GNOME/Cinnamon zeigen sonst "nicht vertrauenswürdiger Starter". Best effort.
                let _ = std::process::Command::new("gio")
                    .args(["set", &target.to_string_lossy(), "metadata::trusted", "true"])
                    .output();
                tracing::info!("Schreibtisch-Starter angelegt: {}", target.display());
                true
            }
            Err(e) => {
                tracing::warn!("Schreibtisch-Starter fehlgeschlagen ({}): {e}", target.display());
                false
            }
        }
    };
    // Marker erst nach Erfolg — sonst beim nächsten Start erneut versuchen. Erst ab
    // jetzt gilt: löscht der Nutzer das Icon bewusst, kommt es nicht wieder.
    if created {
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::write(&marker, b"");
    }
}

/// Allererster Start nach frischer Installation? Wahr, wenn weder eine gespeicherte
/// Konfiguration existiert (Updates haben eine) noch der Willkommens-Marker (deckt
/// mehrfaches Starten vor dem ersten Einstellungen-Speichern ab).
pub fn is_first_run() -> bool {
    let dir = data_dir();
    !dir.join("config.json").exists() && !dir.join(".welcome_shown").exists()
}

/// Hat der Nutzer schon einmal gespeichert? Nur dann ist die gespeicherte Server-Adresse
/// eine Entscheidung von ihm — ohne die Datei enthält der geladene Config nur den
/// eingebauten Standard, und der darf einer Einrichtung nicht widersprechen.
pub fn has_saved_config() -> bool {
    data_dir().join("config.json").exists()
}

/// Merkt sich, dass der Willkommens-Dialog gezeigt wurde — er erscheint genau einmal.
pub fn mark_welcome_shown() {
    let _ = std::fs::create_dir_all(data_dir());
    let _ = std::fs::write(data_dir().join(".welcome_shown"), b"");
}

/// Pfad der Merkerdatei für die Server-Adresse.
pub fn server_hint_path() -> std::path::PathBuf {
    data_dir().join(".server_hint")
}

/// Merkt sich die Server-Adresse für die nächsten Starts. Reiner Text in einer Zeile —
/// die Einrichtungsschale schreibt dieselbe Datei auf dieselbe Weise. Bewusst NICHT
/// `config.json`: die ist nutzerseitig und darf beim ersten Start nicht existieren.
/// Derzeit schreibt nur die Einrichtungsschale; diese Funktion hält das Format auf der
/// Rust-Seite bereit, damit beide Seiten dieselbe Datei schreiben.
#[allow(dead_code)]
pub fn write_server_hint(base: &str) {
    let base = base.trim();
    if base.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(data_dir());
    let _ = std::fs::write(server_hint_path(), format!("{base}\n"));
}

/// Die gemerkte Server-Adresse, wenn eine da und nicht leer ist. Leere Zeilen und
/// Zeilenvorschübe (die Schale schreibt eine Zeile) werden abgeschnitten.
pub fn read_server_hint() -> Option<String> {
    let roh = std::fs::read_to_string(server_hint_path()).ok()?;
    let base = roh.trim().to_string();
    (!base.is_empty()).then_some(base)
}

/// Pfad der Merkerdatei für das Modell — dieselbe Art Datei wie `.server_hint`, eine
/// Zeile reiner Text. Die Einrichtungsschale schreibt sie nach der Modellfrage
/// (`modell_merken` in src/horsti_einrichtung.sh). Bewusst wieder nicht `config.json`.
pub fn modell_hint_path() -> std::path::PathBuf {
    data_dir().join(".modell_hint")
}

/// Das gemerkte Modell, wenn eine Merkerdatei da und nicht leer ist. Der Wert ist der
/// volle Pfad, den die Engine als Modell bekommt — llama-server nennt dieses Modell in
/// `/v1/models`, deshalb ist es auch der Name, den Horst für Anfragen nimmt.
pub fn read_modell_hint() -> Option<String> {
    let roh = std::fs::read_to_string(modell_hint_path()).ok()?;
    let name = roh.trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Schreibtisch-Verzeichnis des Nutzers (lokalisiert via xdg-user-dir, mit Fallbacks).
fn desktop_dir() -> Option<std::path::PathBuf> {
    if let Ok(out) = std::process::Command::new("xdg-user-dir").arg("DESKTOP").output() {
        if out.status.success() {
            let p = std::path::PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    let home = std::path::PathBuf::from(std::env::var("HOME").ok()?);
    for name in ["Schreibtisch", "Desktop"] {
        let p = home.join(name);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

/// Horst runtime configuration — passed to API/CDP/shell modules.
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// LLM API base URL (default: http://127.0.0.1:8080)
    pub api_base: String,
    /// Eigene Adresse für einen dedizierten Embedding-Server (z.B. ein zweites
    /// llama.cpp mit einem kleinen Embedding-Modell auf einer separaten GPU).
    /// Leer = kein eigener Server konfiguriert, `api_base` (der Chat-Server) wird
    /// stattdessen für Embeddings mitverwendet, falls der `--embeddings` unterstützt.
    pub embedding_api_base: String,
    /// API path for completions
    pub api_path: String,
    /// Optional OpenRouter or llama.cpp API key
    pub api_key: Option<String>,
    /// Model name override (None = server default)
    pub model: Option<String>,
    /// Sampling temperature
    pub temperature: Option<f32>,
    /// Sampling-Parameter top_p
    pub top_p: f32,
    /// Sampling-Parameter top_k
    pub top_k: u32,
    /// Denk-Stufe des Modells: off / low / medium / high. Standard medium — Thinking
    /// ist an. Wie es dem Server mitgeteilt wird, steht in `api::client::apply_reasoning`.
    pub reasoning_effort: String,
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
            embedding_api_base: String::new(),
            api_path: "/v1/chat/completions".to_string(),
            api_key: None,
            model: None,
            temperature: None,
            top_p: 0.95,
            top_k: 40,
            reasoning_effort: "medium".to_string(),
            whitelist: Vec::new(),
            blacklist: Vec::new(),
            debug: false,
        }
    }
}

impl AppConfig {
    /// Zieladresse für Embedding-Aufrufe: der dedizierte Server, falls konfiguriert,
    /// sonst der Chat-Server als Fallback (funktioniert nur, wenn der auch
    /// `--embeddings` unterstützt).
    pub fn embedding_url(&self) -> &str {
        if self.embedding_api_base.is_empty() {
            &self.api_base
        } else {
            &self.embedding_api_base
        }
    }
}
