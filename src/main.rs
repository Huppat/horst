mod agent;
mod api;
mod config;
mod conversation;
mod dbus;
mod dbus_service;
mod fs;
mod gui;
mod ipc;
mod llm_server_setup;
mod memory;
mod net;
mod nvidia;
mod openrouter;
mod safety;
mod shell;
mod skills;
mod terminal_launch;
mod web;

use anyhow::Result;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tracing::{info, warn};

use crate::config::AppConfig;
use crate::openrouter::HorstConfig;

#[tokio::main]
async fn main() -> Result<()> {
    // Electron startet das Backend mit NO_AT_BRIDGE=1 — jedes von Horsti gestartete
    // GUI-Programm erbt das und lädt die Accessibility-Bridge NIE, egal was gsettings
    // sagt. Die Fenster wären dann für die GUI-Steuerung (AT-SPI) unsichtbar. Hier
    // ganz am Anfang entfernen, bevor irgendein Kindprozess entsteht.
    std::env::remove_var("NO_AT_BRIDGE");

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("horst=info".parse()?),
        )
        .init();

    info!("Horsti Backend startet");

    // Horstis Zuhause: alte Daten von ~/.local/share/horst nach ~/.local/share/horsti
    // umziehen (einmalig) und das Startskript ~/bin/horsti bereitstellen.
    config::migrate_legacy_home();
    config::ensure_launcher();
    config::ensure_desktop_starter();

    // Skill-Ordner mit Standard-Anleitungen anlegen (überschreibt nie Vorhandenes).
    skills::ensure_default_skills();

    // AT-SPI-Helfer für die GUI-Steuerung bereitstellen.
    gui::ensure_helper();

    // Autarkes NVIDIA-Setup-Skript bereitstellen (läuft ohne KI im Terminal).
    nvidia::ensure_setup_script();

    // Persistente Konfiguration laden (aus ~/.config/horst/config.json)
    let horst_cfg = HorstConfig::load();
    let startup_model = if horst_cfg.mode == "openrouter" { &horst_cfg.openrouter_model } else { &horst_cfg.local_model };
    info!("Modus: {}, Modell: {}", horst_cfg.mode, startup_model);

    // Basis-AppConfig aus Umgebungsvariablen (Fallback auf gespeicherte Werte)
    let base_config = AppConfig {
        api_base: std::env::var("HORST_API_BASE")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| if !horst_cfg.local_api_base.is_empty() { Some(horst_cfg.local_api_base.clone()) } else { None })
            .unwrap_or_else(|| "http://127.0.0.1:8080".to_string()),
        embedding_api_base: std::env::var("HORST_EMBEDDING_API_BASE")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| horst_cfg.embedding_api_base.clone()),
        api_path: "/v1/chat/completions".to_string(),
        api_key: std::env::var("HORST_API_KEY").ok(),
        model: std::env::var("HORST_MODEL")
            .ok()
            .or_else(|| if !horst_cfg.local_model.is_empty() { Some(horst_cfg.local_model.clone()) } else { None }),
        ..AppConfig::default()
    };

    // Kein gespeicherter Temperatur-Override? Dann den Wert des LLM-Servers übernehmen.
    let mut horst_cfg = horst_cfg;
    if horst_cfg.temperature.is_none() {
        if let Some(t) = openrouter::fetch_server_temperature(&base_config.api_base).await {
            info!("Temperatur vom Server übernommen: {t}");
            horst_cfg.temperature = Some(t);
        }
    }

    let live_config: Arc<Mutex<HorstConfig>> = Arc::new(Mutex::new(horst_cfg));

    // Ohne explizites HORST_WORKSPACE gilt der Ordner, aus dem Horsti gestartet wurde,
    // als Zuhause für die ganze Sitzung (Verlauf, Shell-Arbeitsverzeichnis, relative
    // Dateipfade, Debug-Dumps) — jeder Startordner bekommt so seinen eigenen Verlauf,
    // statt dass alles in $HOME landet.
    let workspace = std::env::var("HORST_WORKSPACE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::current_dir()
                .ok()
                .or_else(dirs_home)
                .unwrap_or_else(|| PathBuf::from("/home"))
        });

    let port = std::env::var("HORST_WS_PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(9876);

    // LLM-Erreichbarkeit beim Start prüfen (nur Logging, blockiert nicht)
    {
        let url = base_config.api_base.clone();
        let policy = net::NetworkPolicy::new(
            base_config.whitelist.clone(),
            base_config.blacklist.clone(),
        );
        tokio::spawn(async move {
            match api::health::check(&url, &policy).await {
                Ok(status) => info!("LLM erreichbar ({url}): {status}"),
                Err(e) => warn!("LLM noch nicht erreichbar ({url}): {e}"),
            }
        });
    }

    // Netzwerk-Watcher im Hintergrund: bei Verbindungsverlust den Nutzer warnen
    tokio::spawn(dbus::watch_network(|state| {
        info!("Netzwerk-Status: {state:?}");
        if state == dbus::NetworkState::Disconnected {
            tokio::spawn(async {
                let _ = dbus::notify(
                    "Keine Internetverbindung",
                    "Horst kann gerade nicht im Internet suchen.",
                    dbus::Urgency::Critical,
                ).await;
            });
        }
    }));

    ipc::serve(port, base_config, workspace, live_config).await
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var("HOME").ok().map(PathBuf::from)
}
