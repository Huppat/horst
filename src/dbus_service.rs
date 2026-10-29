//! D-Bus-Dienst für bidirektionale Kommunikation mit Horsti (Server-Seite).
//!
//! Ergänzt das rein clientseitige `dbus.rs` (das nur Notifications sendet und
//! NetworkManager beobachtet) um einen eigenen Dienst auf dem Session-Bus:
//! externe Programme unter demselben Benutzerkonto können Horsti Aufgaben
//! schicken (`SendTask`) und sich für Ereignisse registrieren
//! (`TaskStarted`/`TaskDone`/`TaskError`). Läuft nur, solange der
//! Horsti-Backend-Prozess läuft — kein eigenständiger Hintergrunddienst.
//! Nur Session-Bus, kein Netzwerkzugriff (siehe Design-Spec).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;
use tracing::warn;
use zbus::object_server::SignalContext;

use crate::agent::runner::{
    ApprovalMap, ConversationLog, EinspruchMap, MemoryStore, PasswordMap, QuestionMap, SudoPassword,
    TaskAbortMap,
};
use crate::config::AppConfig;
use crate::ipc::{build_runtime_config, start_chat_task, BackendMsg};
use crate::openrouter::HorstConfig;

pub const BUS_NAME: &str = "de.horsti.Horsti";
pub const OBJECT_PATH: &str = "/de/horsti/Horsti";

/// Hält alle geteilten Ressourcen, die `start_chat_task` braucht — dieselben
/// Arcs, die auch der WebSocket-Handler in `ipc.rs` verwendet.
pub struct HorstiDbus {
    base_config: AppConfig,
    live_config: Arc<Mutex<HorstConfig>>,
    workspace: PathBuf,
    msg_tx: broadcast::Sender<BackendMsg>,
    approvals: ApprovalMap,
    conversation: ConversationLog,
    memory: MemoryStore,
    passwords: PasswordMap,
    sudo_password: SudoPassword,
    questions: QuestionMap,
    /// Dieselbe Karte wie im Chat-Fenster. Es gibt keine D-Bus-Methode zum Einsprechen —
    /// der Task braucht die Karte nur, damit Aufräumen und Neuzündung für ihn genauso
    /// laufen wie für einen Task aus dem Eingabefeld.
    einsprueche: EinspruchMap,
    running_tasks: Arc<Mutex<HashMap<String, tokio::task::JoinHandle<()>>>>,
    task_abort_flags: TaskAbortMap,
}

#[zbus::interface(name = "de.horsti.Horsti1")]
impl HorstiDbus {
    /// Startet eine Aufgabe exakt wie eine Chat-Nachricht aus der Electron-UI —
    /// inklusive Genehmigungsdialog im Horsti-Fenster für riskante Aktionen.
    /// Gibt die task_id zurück, mit der spätere Signale zugeordnet werden können.
    async fn send_task(
        &self,
        text: String,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> zbus::fdo::Result<String> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return Err(zbus::fdo::Error::InvalidArgs(
                "text darf nicht leer sein".to_string(),
            ));
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let id = format!("dbus-{nanos:x}");

        // Vor dem eigentlichen Start eine Blase im Fenster zeigen — sonst taucht nur
        // die Antwort auf, ohne dass ersichtlich ist, woher die Aufgabe kam.
        let _ = self
            .msg_tx
            .send(BackendMsg::ExternalTask {
                id: id.clone(),
                text: text.clone(),
            });

        let config = build_runtime_config(&self.base_config, &self.live_config.lock().unwrap());

        start_chat_task(
            id.clone(),
            text,
            config,
            self.workspace.clone(),
            self.msg_tx.clone(),
            self.approvals.clone(),
            self.conversation.clone(),
            self.memory.clone(),
            self.passwords.clone(),
            self.sudo_password.clone(),
            self.questions.clone(),
            self.einsprueche.clone(),
            self.running_tasks.clone(),
            false,
            self.task_abort_flags.clone(),
            None,
            true,
        )
        .await;

        if let Err(e) = Self::task_started(&ctxt, &id).await {
            warn!("D-Bus-Signal TaskStarted konnte nicht gesendet werden: {e}");
        }

        Ok(id)
    }

    #[zbus(signal)]
    pub async fn task_started(ctxt: &SignalContext<'_>, task_id: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn task_done(ctxt: &SignalContext<'_>, task_id: &str, text: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn task_error(ctxt: &SignalContext<'_>, task_id: &str, message: &str) -> zbus::Result<()>;
}

/// Registriert den D-Bus-Dienst auf dem Session-Bus. Bei Fehlern (kein
/// Session-Bus vorhanden, z. B. headless/SSH-Sitzung) läuft Horsti trotzdem
/// normal weiter — nur eine Log-Zeile, kein harter Fehler. Die zurückgegebene
/// `zbus::Connection` MUSS am Leben gehalten werden (z. B. in den Aufrufer
/// verschoben), sonst wird der Dienst beendet.
#[allow(clippy::too_many_arguments)]
pub async fn register(
    base_config: AppConfig,
    live_config: Arc<Mutex<HorstConfig>>,
    workspace: PathBuf,
    msg_tx: broadcast::Sender<BackendMsg>,
    approvals: ApprovalMap,
    conversation: ConversationLog,
    memory: MemoryStore,
    passwords: PasswordMap,
    sudo_password: SudoPassword,
    questions: QuestionMap,
    einsprueche: EinspruchMap,
    running_tasks: Arc<Mutex<HashMap<String, tokio::task::JoinHandle<()>>>>,
    task_abort_flags: TaskAbortMap,
) -> Option<(zbus::Connection, zbus::object_server::InterfaceRef<HorstiDbus>)> {
    let dbus_iface = HorstiDbus {
        base_config,
        live_config,
        workspace,
        msg_tx,
        approvals,
        conversation,
        memory,
        passwords,
        sudo_password,
        questions,
        einsprueche,
        running_tasks,
        task_abort_flags,
    };

    let builder = match zbus::connection::Builder::session() {
        Ok(b) => b,
        Err(e) => {
            warn!("D-Bus Session-Bus nicht erreichbar, Horsti-Dienst deaktiviert: {e}");
            return None;
        }
    };
    let builder = match builder.serve_at(OBJECT_PATH, dbus_iface) {
        Ok(b) => b,
        Err(e) => {
            warn!("D-Bus-Objekt {OBJECT_PATH} konnte nicht registriert werden: {e}");
            return None;
        }
    };
    let builder = match builder.name(BUS_NAME) {
        Ok(b) => b,
        Err(e) => {
            warn!("D-Bus-Busname {BUS_NAME} konnte nicht reserviert werden: {e}");
            return None;
        }
    };
    let conn = match builder.build().await {
        Ok(c) => c,
        Err(e) => {
            warn!("D-Bus-Dienst konnte nicht gestartet werden: {e}");
            return None;
        }
    };

    let iface_ref = match conn
        .object_server()
        .interface::<_, HorstiDbus>(OBJECT_PATH)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            warn!("D-Bus-Interface {OBJECT_PATH} nicht auffindbar: {e}");
            return None;
        }
    };
    Some((conn, iface_ref))
}
