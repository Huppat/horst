mod agent;
mod api;
mod auslieferung;
mod config;
mod conversation;
mod dbus;
mod dbus_service;
mod einrichtung;
mod flux_lauf;
mod flux_umschalter;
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

    // Vorzeichen --einrichtung: die Einrichtungsroutine ist ein eigener Auftrag. Sie
    // läuft sichtbar im Terminal und ist fertig, wenn das Terminal durch ist — ohne
    // WebSocket, ohne Oberfläche, ohne dass irgendetwas anderes angerührt wird.
    if std::env::args().any(|a| a == "--einrichtung") {
        match einrichtung::run_in_terminal() {
            Ok(()) => {
                info!("Einrichtungsroutine im Terminal gestartet");
                std::process::exit(0);
            }
            Err(meldung) => {
                warn!("Einrichtungsroutine nicht gestartet: {meldung}");
                // Dieselbe Meldung geht auch auf den Ausgabe-Kanal: das Installer-Fenster
                // liest die Ausgabe dieses Prozesses und zeigt sie in den technischen
                // Details, statt den Nutzer mit einem verschlossenen Fenster stehen zu lassen.
                eprintln!("{meldung}");
                std::process::exit(1);
            }
        }
    }

    // Vorzeichen --auslieferung: der Update-Weg des Installers, für einen Rechner, auf dem
    // Horst schon installiert ist. Es wird nichts eingerichtet und nichts installiert — nur
    // die Dateien, die Horst ausliefert, kommen auf den Stand dieses Programms (der Installer
    // hat das Paket gerade erst aktualisiert). Nötig ist das, weil Horst seine Dateien sonst
    // nur anlegt, wenn sie FEHLEN: einem vorhandenen Umschalter und vorhandenen Anleitungen
    // bringt ein Update sonst nichts. Jede ersetzte Datei wird vorher gesichert.
    if std::env::args().any(|a| a == "--auslieferung") {
        for meldung in auslieferung::erneuern() {
            // Der Installer liest die Ausgabe dieses Prozesses und zeigt sie als Details.
            println!("{meldung}");
        }
        std::process::exit(0);
    }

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

    // FLUX-Umschalter bereitstellen (Bilder erzeugen, während der Modellserver paused).
    // Ausgeliefert wird die Vorlage mit leerem Maschinenblock; die Einrichtungsroutine füllt
    // ihn. Ein eigener Umschalter des Nutzers wird nie überschrieben.
    flux_umschalter::ensure_umschalter();

    // Persistente Konfiguration laden (aus ~/.config/horst/config.json)
    let horst_cfg = HorstConfig::load();
    let startup_model = if horst_cfg.mode == "openrouter" { &horst_cfg.openrouter_model } else { &horst_cfg.local_model };
    info!("Modus: {}, Modell: {}", horst_cfg.mode, startup_model);

    // Basis-AppConfig aus Umgebungsvariablen (Fallback auf gespeicherte Werte, dann auf
    // die Merkerdatei der Einrichtung, zuletzt auf die Standardadresse). Eine später in
    // der Oberfläche gespeicherte Adresse gewinnt immer gegen die Merkerdatei.
    let base_config = AppConfig {
        api_base: std::env::var("HORST_API_BASE")
            .ok()
            .filter(|s| !s.is_empty())
            // Eine gespeicherte Adresse gewinnt immer, auch gegen die Merkerdatei. Ohne
            // gespeicherte Datei ist der geladene Wert nur der eingebaute Standard — keine
            // Entscheidung des Nutzers, und der stellt sich vor die Einrichtung.
            .or_else(|| if crate::config::has_saved_config() && !horst_cfg.local_api_base.is_empty() { Some(horst_cfg.local_api_base.clone()) } else { None })
            .or_else(crate::config::read_server_hint)
            .unwrap_or_else(|| "http://127.0.0.1:8080".to_string()),
        embedding_api_base: std::env::var("HORST_EMBEDDING_API_BASE")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| horst_cfg.embedding_api_base.clone()),
        api_path: "/v1/chat/completions".to_string(),
        api_key: std::env::var("HORST_API_KEY").ok(),
        model: std::env::var("HORST_MODEL")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| if !horst_cfg.local_model.is_empty() { Some(horst_cfg.local_model.clone()) } else { None })
            // Was die Einrichtungsschale gewählt hat, steht ganz hinten: eine von Hand
            // gespeicherte Modellentscheidung gewinnt immer gegen die Merkerdatei — genau
            // wie bei der Server-Adresse eine gespeicherte Adresse gewinnt.
            .or_else(crate::config::read_modell_hint),
        ..AppConfig::default()
    };
    info!("Server-Adresse: {}", base_config.api_base);

    // Kein gespeicherter Temperatur-Override? Dann den Wert des LLM-Servers übernehmen.
    let mut horst_cfg = horst_cfg;
    if horst_cfg.temperature.is_none() {
        if let Some(t) = openrouter::fetch_server_temperature(&base_config.api_base).await {
            info!("Temperatur vom Server übernommen: {t}");
            horst_cfg.temperature = Some(t);
        }
    }

    let live_config: Arc<Mutex<HorstConfig>> = Arc::new(Mutex::new(horst_cfg));

    // Das Zuhause für die ganze Sitzung (Verlauf, Fakten, Shell-Arbeitsverzeichnis,
    // relative Dateipfade, Debug-Dumps): erst ein gesagtes --workspace, dann
    // HORST_WORKSPACE (Electron setzt es für jedes Fenster auf dessen Projektordner),
    // zuletzt der Startordner — so bekommt jeder Start seinen eigenen Verlauf, statt
    // dass alles in $HOME landet.
    let workspace = workspace_aus_argumenten()
        .or_else(|| {
            std::env::var("HORST_WORKSPACE")
                .ok()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| {
            std::env::current_dir()
                .ok()
                .or_else(dirs_home)
                .unwrap_or_else(|| PathBuf::from("/home"))
        });
    // Ohne diese Zeile ist später nicht rekonstruierbar, in welchem Ordner eine
    // Instanz gelaufen ist — der Grund, warum gemischte Verläufe lange unerklärlich blieben.
    info!("Workspace: {}", workspace.display());
    // Auch den Kindprozessen (Befehle, Horst-Instanzen) mitgeben, damit jeder Fallback
    // auf HORST_WORKSPACE denselben Ordner sieht wie diese Instanz.
    std::env::set_var("HORST_WORKSPACE", &workspace);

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

/// `--workspace <pfad>`: derselbe Ordner wie HORST_WORKSPACE, nur direkt aufs Backend
/// gesagt. Gewinnt vor der Umgebungsvariable, damit ein Skript benennen kann, was es meint.
fn workspace_aus_argumenten() -> Option<PathBuf> {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == "--workspace" {
            return Some(PathBuf::from(&args[i + 1]));
        }
        i += 1;
    }
    None
}
