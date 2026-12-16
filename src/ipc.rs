/// WebSocket-Server: Horst-Backend kommuniziert mit Electron (und ggf. weiteren IPC-Clients
/// wie Analyse-/Debug-Tools) über JSON-Nachrichten. Vollständiges, aktuelles Protokoll:
/// siehe `ElectronMsg`/`BackendMsg` unten sowie `docs/howto-connect-horst.md`.
/// Jede ausgehende Nachricht trägt zusätzlich ein `seq`-Feld (monoton, pro Verbindung) zur
/// zweifelsfreien Reihenfolge-Rekonstruktion (siehe `BackendMsg::to_json`).

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_tungstenite::{accept_async, tungstenite::Message};
use tracing::{error, info, warn};

use crate::agent::runner::{ApprovalMap, ConversationLog, EinspruchMap, MemoryStore, PasswordMap, QuestionMap, Runner, SudoPassword, TaskAbortMap};
use crate::config::AppConfig;
use crate::conversation::Conversation;
use crate::memory::Memory;
use crate::dbus_service::HorstiDbus;
use crate::openrouter::{HorstConfig, ModelInfo};

// ── Nachrichten ──────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ElectronMsg {
    Chat {
        id: String,
        text: String,
        #[serde(default)]
        plan_mode: bool,
        /// Per Dropdown im Eingabefeld gewählte Anleitung — gilt nur für diesen einen
        /// Task, nicht dauerhaft. `None`/leer = kein erzwungener Skill.
        #[serde(default)]
        skill: Option<String>,
    },
    Approve { id: String, approved: bool },
    Password { id: String, value: String },
    Answer { id: String, value: String },
    /// "Einspruch" aus dem Eingabefeld, während der Task im Fenster noch läuft: ein Satz,
    /// der in den laufenden Verlauf gehört, statt eine neue Aufgabe zu starten. Er bricht
    /// nichts ab — er landet als echter user-Turn an der nächsten Runden-Grenze, also
    /// nachdem der gerade laufende Schritt fertig ist.
    Inject { id: String, text: String },
    Cancel { id: String },
    GetConfig,
    SaveConfig {
        mode: String,
        local_api_base: String,
        local_model: String,
        openrouter_api_key: String,
        openrouter_model: String,
        #[serde(default)]
        temperature: Option<f32>,
        #[serde(default)]
        top_p: Option<f32>,
        #[serde(default)]
        top_k: Option<u32>,
        /// Denk-Stufe (off/low/medium/high). None = unverändert lassen.
        #[serde(default)]
        reasoning_effort: Option<String>,
        /// Verdichtungsschwelle in % des Kontextfensters (None = unverändert lassen).
        #[serde(default)]
        compact_percent: Option<u8>,
        /// Adresse eines dedizierten Embedding-Servers (None = unverändert lassen —
        /// wichtig, damit eine ältere UI ohne dieses Feld nicht versehentlich einen
        /// gesetzten Wert auf leer zurücksetzt).
        #[serde(default)]
        embedding_api_base: Option<String>,
    },
    FetchModels { api_key: String },
    GetSkills,
    ClearHistory,
    /// Startet das autarke NVIDIA-Setup-Skript in einem sichtbaren Terminal (ohne KI).
    RunDriverSetup,
    /// Startet das autarke LLM-Server-Setup-Skript in einem sichtbaren Terminal (ohne KI).
    RunLlmServerSetup,
    Ping,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BackendMsg {
    /// Spiegelt eine eingehende `chat`-Nachricht zurück an ALLE IPC-Clients (auch den
    /// sendenden) — reines Live-Monitoring-Signal. Ohne dieses Echo sieht ein zweiter
    /// verbundener Client (z.B. ein Analyse-Tool) nur die Antwort-Ereignisse eines Tasks,
    /// nie den ursprünglichen Prompt-Text selbst.
    ChatEcho { id: String, text: String },
    /// Eine `inject`-Einsprache ist jetzt als user-Turn im Verlauf dieses Tasks stehen —
    /// gemeldet vom Runner in dem Moment, in dem er sie einsetzt, also NACH dem Schritt,
    /// der gerade noch lief. Vorher hat die Oberfläche den Satz schon als wartende Blase
    /// gezeigt; dieses Frame ist die Übernahme, nicht die Annahme.
    Injected { id: String, text: String },
    /// Ein Planschritt ist fertig. Die Schritt-Zahlen und -Texte kommen aus Horsts eigenem
    /// Plan (`setze_plan`), nicht aus einer Modell-Aussage — `state` ist der Arbeitsstand,
    /// den Horst sich in diesem Moment selbst fortschreibt (vorher blieb er nur in der
    /// Conversation und war dem Nutzer unsichtbar). Nur live, nirgends gespeichert.
    ProgressNote {
        id: String,
        /// Erster Schritt, den dieser `setze_plan`-Aufruf abhakt.
        done_step: usize,
        /// Letzter Schritt, den derselbe Aufruf abhakt — bei einem Sprung des Zählers
        /// mehrere Nummern höher als `done_step`, weil das Modell mehrere Schritte in
        /// einem Arbeitsgang erledigt hat.
        done_step_bis: usize,
        done_text: String,
        /// Die Schritttexte aller abgehakten Schritte, in Nummernreihenfolge.
        done_texts: Vec<String>,
        total_steps: usize,
        next_text: Option<String>,
        state: String,
    },
    Token { id: String, text: String },
    /// Denktext-Häppchen einer Modell-Runde (Reasoning-Feld des Servers), getrennt von
    /// `Token` — die Oberfläche schreibt es in die Denk-Leiste, nie in die Antwort-Blase.
    /// Nur live: der Text wird nirgends gespeichert (siehe `ModelResponse::reasoning`).
    ReasoningDelta { id: String, text: String },
    /// Horst stellt eine Modell-Anfrage zurück, weil ein FLUX-Lauf den Text-Server für die
    /// Bildrechnung herunterfährt (`agent::runner::flux_warten`). `message` sagt, was der
    /// Umschalter gerade meldet und wie lange schon — die Oberfläche füllt damit ihre
    /// Denk-Leiste, statt den Task für einen Moment ohne jede Erklärung stehen zu lassen.
    /// Nur live, nirgends gespeichert.
    ServerWait { id: String, message: String },
    /// Tool-Calls vom LLM (vor der Genehmigung) — für Live-Monitoring.
    LlmToolCall { id: String, tool: String, arguments: String },
    ToolRequest { id: String, command: String, reason: String },
    PasswordRequest { id: String },
    /// `options` leer = Freitext-Antwort; sonst zeigt die UI eine wählbare Liste
    /// (klickbar, per Zahl oder Pfeil+Enter), deren gewählter Text als Antwort zurückkommt.
    QuestionRequest { id: String, question: String, options: Vec<String> },
    /// `retry_streak`: Anzahl aufeinanderfolgender erfolgloser Runden bis hierhin
    /// (Werkzeug-Fehlschlag oder untätige Runde) — 0 nach jedem Erfolg. Erlaubt der
    /// UI, ab einer bestimmten Schwelle die Einzel-Fehlermeldungen auszublenden und
    /// stattdessen kurze, beruhigende Zwischenmeldungen zu zeigen, statt den Chat mit
    /// jedem gescheiterten Versuch zu überladen.
    ToolResult { id: String, ok: bool, tool: String, label: Option<String>, output: String, retry_streak: usize },
    Done { id: String, text: String },
    Error { id: String, message: String },
    /// Provider-Dialekt-Auffälligkeit erkannt (z.B. Modell steckt Antworttext trotz
    /// abgeschalteten Reasonings ins `reasoning`-Feld statt `content`) — vorher nur als
    /// `tracing::warn!` sichtbar, jetzt zusätzlich über IPC für Analyse-Tools/Sniffer.
    DialectWarning { id: String, detail: String },
    /// Der Gesprächsverlauf wurde verdichtet: die ältesten Turns wurden per KI-Aufruf
    /// (demselben schwachen lokalen Modell, das Horst ohnehin bedient!) in die rollierende
    /// Zusammenfassung gefaltet. Ohne dieses Ereignis war die Verdichtung komplett
    /// unsichtbar — weder DASS sie stattfand noch WAS dabei aus dem Verlauf verschwand
    /// war für einen IPC-Client erkennbar. `old_summary`/`new_summary` erlauben zu
    /// beurteilen, ob das Modell beim Zusammenfassen wichtige Details (Dateinamen,
    /// Entscheidungen, offene Aufgaben) verloren oder verfälscht hat. `failed` = die
    /// KI-Zusammenfassung schlug fehl, der Verlauf blieb unverändert (siehe `summarize()`
    /// im Runner) — dann bleiben die Turns einfach weiter wachsen, bis der nächste
    /// Versuch klappt oder der Kontext hart überläuft.
    CompactionEvent {
        id: String,
        folded_turns: usize,
        tokens_before: usize,
        tokens_after: usize,
        old_summary: String,
        new_summary: String,
        failed: bool,
        /// Ob der zusätzliche, separate Fakten-Abgleich (FactStore) bei dieser
        /// Kompaktierung erfolgreich war und die Datei aktualisiert hat.
        facts_updated: bool,
    },
    /// Eine Aufgabe kam von außen (D-Bus SendTask, nicht aus dem Fenster getippt) —
    /// die UI zeigt sie als eigene Blase, damit klar ist, woher die folgende Antwort kam.
    ExternalTask { id: String, text: String },
    /// Beginn einer neuen Modell-Runde (vor dem Streaming) — für klare Trennung
    /// zwischen Retry-Runden in der UI. `reason` benennt den auslösenden Sicherheitsnetz-
    /// Fall (z.B. "pending_question" oder "no_tool_used"), damit ein Client nicht nur
    /// sieht DASS retryt wurde, sondern WARUM.
    /// `retry_streak`: siehe `ToolResult` — dieselbe Zählung, hier für die
    /// werkzeuglosen Retry-Gründe (`pending_question`/`no_tool_used`).
    RoundStart { id: String, reason: String, retry_streak: usize },
    /// Token-Verbrauch EINER Modell-Anfrage — nach jeder Anfrage, also pro Runde
    /// (0.1.130 hatte diese Meldung auf einmal pro Task reduziert; die UI akkumulierte
    /// aber unverändert pro Rahmen und zählte dadurch nur die Schlussrunde).
    /// `round_tokens`: Ausgabe-Tokens der Anfrage — die UI rastet damit die
    /// "Schritt"-Anzeige auf die echte Zählung ein.
    /// `all_tokens`: Eingabe- plus Ausgabe-Tokens — daraus akkumuliert die UI "Gesamt".
    /// `side_call`: true bei Nebenaufrufen ohne Runden-Bezug (Verdichtung, Fakten-Scan,
    /// Abschluss-Prüfung) und bei verworfenen Retry-Runden — die zählen nur in "Gesamt".
    Usage {
        id: String,
        round_tokens: u64,
        all_tokens: u64,
        side_call: bool,
    },
    Config {
        mode: String,
        local_api_base: String,
        local_model: String,
        openrouter_api_key: String,
        openrouter_model: String,
        temperature: Option<f32>,
        top_p: f32,
        top_k: u32,
        reasoning_effort: String,
        compact_percent: u8,
        embedding_api_base: String,
    },
    ConfigSaved,
    HistoryCleared,
    Models { models: Vec<ModelInfo> },
    /// Verfügbare Anleitungen (Skills) mit Inhalt — für das Einstellungs-Panel.
    Skills { skills: Vec<SkillEntry> },
    /// NVIDIA-Karte ohne brauchbaren Treiber erkannt (nouveau/kein nvcc). `task` ist
    /// der fertige Auftrag, den die UI bei "Installieren" als Chat-Task abschickt.
    GpuWarning { message: String },
    /// Allererster Start nach frischer Installation: die UI zeigt den
    /// Willkommens-Dialog (lokaler KI-Server). `server_found` = auf 127.0.0.1:8080
    /// antwortet bereits ein Server.
    Welcome { server_found: bool },
    Pong,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SkillEntry {
    pub name: String,
    pub content: String,
}

/// Sequenznummer pro IPC-Verbindung, beginnend bei 1 — siehe `to_json`.
///
/// Bewusst kein globaler Zähler: der war es vorher, wurde aber von jeder Verbindung
/// einzeln verbraucht (der Sink-Task läuft pro Verbindung), sah jede Verbindung für
/// dieselbe Nachricht eine andere Nummer, und Lücken waren Normalzustand — Verlust war
/// damit nicht erkennbar.
impl BackendMsg {
    /// `seq` ist die Stellung dieser Nachricht im Strom DER Verbindung, die sie gerade
    /// ausschickt. Normalerweise rückt sie um genau 1; überspringt die Verbindung
    /// Nachrichten (zu langsamer Client), rückt sie um die Anzahl der Übersprungenen —
    /// eine Lücke in der eigenen Folge sagt einem Client also, dass ihm Meldungen fehlen,
    /// und ihre Größe sagt, wie viele.
    pub fn to_json(&self, seq: u64) -> String {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::Object(mut map)) => {
                map.insert("seq".to_string(), serde_json::Value::from(seq));
                serde_json::to_string(&map)
                    .unwrap_or_else(|_| r#"{"type":"error","id":"?","message":"serialization failed"}"#.to_string())
            }
            _ => r#"{"type":"error","id":"?","message":"serialization failed"}"#.to_string(),
        }
    }
}

// ── Server ────────────────────────────────────────────────────────────────────

pub async fn serve(
    _port_hint: u16,
    base_config: AppConfig,
    workspace: PathBuf,
    live_config: Arc<Mutex<HorstConfig>>,
) -> Result<()> {
    // Port 0 → Betriebssystem wählt einen freien Port; kein Konflikt bei Neustart
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    info!("Horst WebSocket lauscht auf ws://127.0.0.1:{port}");

    // Port an Electron signalisieren (stdout) — explizit flushen,
    // da stdout als Pipe vollgepuffert ist und sonst nie ankäme.
    println!("HORST_WS_PORT={port}");
    let _ = std::io::Write::flush(&mut std::io::stdout());

    // Broadcast-Kanal: BackendMsg wird an ALLE verbundenen Clients gesendet.
    // Kapazität 128 reicht für Token-Streaming + Statusmeldungen.
    let (broadcast_tx, _broadcast_rx) = broadcast::channel::<BackendMsg>(128);

    while let Ok((stream, peer)) = listener.accept().await {
        info!("Neue Verbindung von {peer}");
        let base_config = base_config.clone();
        let workspace = workspace.clone();
        let live_config = live_config.clone();
        let broadcast_tx = broadcast_tx.clone();
        tokio::spawn(handle_connection(stream, base_config, workspace, live_config, broadcast_tx));
    }

    Ok(())
}

// ── Verbindungs-Handler ───────────────────────────────────────────────────────

async fn handle_connection(
    stream: TcpStream,
    base_config: AppConfig,
    workspace: PathBuf,
    live_config: Arc<Mutex<HorstConfig>>,
    broadcast_tx: broadcast::Sender<BackendMsg>,
) {
    let ws = match accept_async(stream).await {
        Ok(ws) => ws,
        Err(e) => { error!("WebSocket-Handshake fehlgeschlagen: {e}"); return; }
    };

    let (mut sink, mut source) = ws.split();

    // Räumt beim Verbindungsende (Horst geschlossen) nicht-dauerhafte
    // Hintergrund-Befehle auf.
    let _bg_guard = crate::shell::background::BackgroundCleanupGuard::new();

    // Broadcast-Empfänger: dieser Client erhält alle BackendMsg-Nachrichten.
    let mut broadcast_rx = broadcast_tx.subscribe();

    // Kanal: Runner → Broadcast-Sender (nicht mehr lokaler Kanal).
    let msg_tx = broadcast_tx.clone();

    // Approval-Map: task_id → oneshot-Sender
    let approvals: ApprovalMap = Arc::new(Mutex::new(HashMap::new()));

    // sudo-Passwort: ausstehende Anfragen + das für diese Sitzung gemerkte Passwort
    let passwords: PasswordMap = Arc::new(Mutex::new(HashMap::new()));
    let sudo_password: SudoPassword = Arc::new(Mutex::new(None));

    // Ausstehende frage_nutzer-Anfragen: task_id → oneshot-Sender
    let questions: QuestionMap = Arc::new(Mutex::new(HashMap::new()));

    // Mitten in einem laufenden Task eingesprochene Sätze: task_id → Texte. Hier wartet
    // nichts auf eine Antwort — die Sätze warten auf ihren Rundenrand, den der Runner
    // erreicht, bevor die nächste Modell-Anfrage rausgeht.
    let einsprueche: EinspruchMap = Arc::new(Mutex::new(HashMap::new()));

    // Laufende Task-Handles (task_id → JoinHandle): ermöglicht echtes Abbrechen.
    let running_tasks: Arc<Mutex<HashMap<String, tokio::task::JoinHandle<()>>>> =
        Arc::new(Mutex::new(HashMap::new()));

    // Task-gebundene Abbruch-Flags (task_id → AtomicBool): wird beim Stopp-Klick
    // gesetzt, damit ein blockierender run_shell-Aufruf sofort gekillt wird —
    // JoinHandle::abort() allein kann eine synchrone Schleife nicht unterbrechen.
    let task_abort_flags: TaskAbortMap = Arc::new(Mutex::new(HashMap::new()));

    // Persistenter Gesprächsverlauf + Langzeit-Gedächtnis (von Platte geladen)
    let conversation: ConversationLog = Arc::new(Mutex::new(Conversation::load(&workspace)));
    let memory: MemoryStore = Arc::new(Mutex::new(Memory::load()));

    // D-Bus-Dienst registrieren (bidirektionale Kommunikation für externe
    // Programme, siehe docs/superpowers/specs/2026-07-05-dbus-bidirektional-design.md).
    // Scheitert best effort (z. B. kein Session-Bus, headless) — Horsti läuft normal
    // weiter. Die Connection wird unten in den sink_task verschoben, damit sie
    // solange lebt wie die WebSocket-Verbindung.
    let dbus_registration = crate::dbus_service::register(
        base_config.clone(),
        live_config.clone(),
        workspace.clone(),
        msg_tx.clone(),
        approvals.clone(),
        conversation.clone(),
        memory.clone(),
        passwords.clone(),
        sudo_password.clone(),
        questions.clone(),
        // Dieselbe Karte wie im Fenster: der D-Bus bekommt keinen eigenen Weg zum
        // Einsprechen (es gibt keine SendTask-Einsprache-Methode), aber sein Task braucht
        // die Karte, damit Aufräumen und Neuzündung für ihn genauso laufen wie für alles andere.
        einsprueche.clone(),
        running_tasks.clone(),
        task_abort_flags.clone(),
    ).await;

    // GPU-Prüfung: NVIDIA-Karte mit nouveau/fehlendem Treiber? Dann der UI eine
    // Warnung samt fertigem Installations-Task schicken (blockiert den Start nicht).
    {
        let tx = msg_tx.clone();
        tokio::spawn(async move {
            let problem = tokio::task::spawn_blocking(crate::nvidia::check).await.ok().flatten();
            if let Some(p) = problem {
                let _ = tx.send(BackendMsg::GpuWarning { message: p.message });
            }
        });
    }

    // Allererster Start nach frischer Installation: Willkommens-Dialog anstoßen
    // (lokaler KI-Server). Der Marker sorgt dafür, dass das genau einmal passiert.
    if crate::config::is_first_run() {
        crate::config::mark_welcome_shown();
        let tx = msg_tx.clone();
        // Dieselbe Adresse wie der Rest des Backends: Hausnummer aus Umgebungsvariable,
        // gespeicherter Einstellung, Merkerdatei der Einrichtung oder Standardadresse.
        let sonde = format!("{}/v1/models", base_config.api_base.trim_end_matches('/'));
        tokio::spawn(async move {
            // Läuft lokal schon ein Server? Kurzer Ping, damit der "Ja"-Klick im
            // Dialog direkt bestätigen kann statt ins Leere zu fragen.
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(3))
                .build();
            let server_found = match client {
                Ok(c) => c
                    .get(&sonde)
                    .send()
                    .await
                    .map(|r| r.status().is_success())
                    .unwrap_or(false),
                Err(_) => false,
            };
            let _ = tx.send(BackendMsg::Welcome { server_found });
        });
    }

    // Ältere Gedächtnis-Einträge ohne Bedeutungsvektor im Hintergrund nachrüsten,
    // damit der semantische Abruf auch Alt-Einträge findet. Best effort: ohne
    // Embedding-Server (kein --embeddings-Flag) passiert einfach nichts.
    {
        let memory = memory.clone();
        let embedding_api_base = base_config.embedding_url().to_string();
        tokio::spawn(async move {
            let missing = memory.lock().unwrap().missing_embeddings();
            if missing.is_empty() {
                return;
            }
            let mut done = 0usize;
            for (title, text) in missing {
                let Some(v) = crate::api::embeddings::embed(&embedding_api_base, &text).await else {
                    return; // Server liefert keine Embeddings → gar nicht weiterprobieren
                };
                memory.lock().unwrap().set_embedding(&title, v);
                done += 1;
            }
            if done > 0 {
                let _ = memory.lock().unwrap().save();
                info!("Gedächtnis: {done} Embedding(s) nachgerüstet");
            }
        });
    }

    // Verdichtungsschwelle an die echte Kontextgröße des lokalen Servers koppeln
    // (Prozentsatz ist Nutzer-Einstellung). n_ctx wird gemerkt, damit ein geänderter
    // Prozentsatz beim Speichern der Einstellungen sofort neu angewendet werden kann.
    // Wechselt der Nutzer später auf OpenRouter, bleibt die lokale Schwelle stehen —
    // dort sind die Kontexte meist größer, früheres Verdichten schadet nicht.
    let server_ctx: Option<usize> =
        crate::openrouter::fetch_server_context_size(&base_config.api_base).await;
    if let Some(n_ctx) = server_ctx {
        let percent = live_config.lock().unwrap().compact_percent;
        let threshold = crate::conversation::threshold_for_context(n_ctx, percent);
        conversation.lock().unwrap().set_compact_threshold(threshold);
        info!("Kontextgröße des Servers: {n_ctx} Tokens → Verdichtung ab ~{threshold} Tokens ({percent} %)");
    } else {
        info!(
            "Kontextgröße nicht abfragbar — Verdichtungs-Fallback bleibt bei {} Tokens",
            crate::conversation::COMPACT_THRESHOLD_TOKENS
        );
    }

    // Sink-Forwarding-Task: empfängt BackendMsg aus dem Broadcast-Kanal,
    // sendet sie per WebSocket UND spiegelt Done/Error als D-Bus-Signal
    // (falls der Dienst registriert ist) — unabhängig davon, ob die Aufgabe
    // über D-Bus oder die UI gestartet wurde.
    let sink_task = {
        tokio::spawn(async move {
            // Nummer nur für diese Verbindung (siehe `BackendMsg::to_json`).
            let mut conn_seq: u64 = 1;
            loop {
                let msg = match broadcast_rx.recv().await {
                    Ok(msg) => msg,
                    // Der Client war zu langsam und hat Meldungen im Rückstau verloren.
                    // `while let Ok(..)` ließ den Task hier still enden: die Verbindung
                    // blieb offen, der Client bekam ab da nichts mehr zu sehen. Nach
                    // `Lagged` ist der Empfänger weiter brauchbar (er springt auf die
                    // nächste Meldung) — also weiterzuhören, aber im Log sichtbar, und die
                    // Lücke in der eigenen Zählung dem Client zeigen.
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(
                            "IPC-Empfang rückständig: {skipped} Meldungen übersprungen \
                             (Client zu langsam) — Empfang läuft weiter"
                        );
                        conn_seq += skipped;
                        continue;
                    }
                    // Kanal geschlossen, es gibt nichts mehr zu empfangen (alle Sender weg).
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if let Some((_conn, iface_ref)) = &dbus_registration {
                    let ctxt = iface_ref.signal_context();
                    match &msg {
                        BackendMsg::Done { id, text } => {
                            if let Err(e) = HorstiDbus::task_done(ctxt, id, text).await {
                                warn!("D-Bus-Signal TaskDone fehlgeschlagen: {e}");
                            }
                        }
                        BackendMsg::Error { id, message } => {
                            if let Err(e) = HorstiDbus::task_error(ctxt, id, message).await {
                                warn!("D-Bus-Signal TaskError fehlgeschlagen: {e}");
                            }
                        }
                        _ => {}
                    }
                }
                let json = msg.to_json(conn_seq);
                conn_seq += 1;
                if sink.send(Message::Text(json.into())).await.is_err() {
                    break;
                }
            }
        })
    };

    // Haupt-Empfangsschleife
    while let Some(raw) = source.next().await {
        let raw = match raw {
            Ok(m) => m,
            Err(e) => { warn!("WebSocket-Lesefehler: {e}"); break; }
        };

        let text = match raw {
            Message::Text(t) => t,
            Message::Close(_) => break,
            _ => continue,
        };

        let msg: ElectronMsg = match serde_json::from_str(&text) {
            Ok(m) => m,
            Err(e) => {
                let _ = msg_tx.send(BackendMsg::Error {
                    id: "?".to_string(),
                    message: format!("Ungültige Nachricht: {e}"),
                });
                continue;
            }
        };

        match msg {
            ElectronMsg::Ping => {
                let _ = msg_tx.send(BackendMsg::Pong);
            }

            ElectronMsg::RunDriverSetup => {
                // Sichtbares Terminal mit dem autarken Setup-Skript — kein KI-Aufruf.
                if let Err(e) = crate::nvidia::run_setup_in_terminal() {
                    let _ = msg_tx
                        .send(BackendMsg::Error { id: "driver-setup".to_string(), message: e });
                }
            }

            ElectronMsg::RunLlmServerSetup => {
                // Sichtbares Terminal mit der Einrichtungsroutine — kein KI-Aufruf,
                // funktioniert also auch ganz ohne konfigurierten Server. Der Name der
                // Nachricht bleibt, weil die Electron-Seite ihn so schickt; eingerichtet
                // wird jetzt das Ganze (Engine, Modellordner, Bild-Erzeugung). Das alte
                // LLM-Server-Setup liegt weiter unverändert im Repo.
                if let Err(e) = crate::einrichtung::run_in_terminal() {
                    let _ = msg_tx.send(BackendMsg::Error {
                        id: "einrichtung".to_string(),
                        message: e,
                    });
                }
            }

            ElectronMsg::GetConfig => {
                let cfg = live_config.lock().unwrap().clone();
                let _ = msg_tx.send(BackendMsg::Config {
                    mode: cfg.mode,
                    local_api_base: cfg.local_api_base,
                    local_model: cfg.local_model,
                    openrouter_api_key: cfg.openrouter_api_key,
                    openrouter_model: cfg.openrouter_model,
                    temperature: cfg.temperature,
                    top_p: cfg.top_p,
                    top_k: cfg.top_k,
                    reasoning_effort: cfg.reasoning_effort,
                    compact_percent: cfg.compact_percent,
                    embedding_api_base: cfg.embedding_api_base,
                });
            }

            ElectronMsg::SaveConfig {
                mode, local_api_base, local_model, openrouter_api_key, openrouter_model,
                temperature, top_p, top_k, reasoning_effort, compact_percent, embedding_api_base,
            } => {
                let effective_percent = {
                    let mut cfg = live_config.lock().unwrap();
                    cfg.mode = mode;
                    cfg.local_api_base = local_api_base;
                    cfg.local_model = local_model;
                    cfg.openrouter_api_key = openrouter_api_key;
                    cfg.openrouter_model = openrouter_model;
                    cfg.temperature = temperature;
                    if let Some(p) = top_p {
                        cfg.top_p = p;
                    }
                    if let Some(k) = top_k {
                        cfg.top_k = k;
                    }
                    if let Some(level) = reasoning_effort {
                        // Unbekannte Eingabe lässt die bisherige Stufe stehen — ein
                        // Tippfehler schaltet Denken nicht still aus.
                        cfg.reasoning_effort =
                            crate::api::client::normalize_reasoning_effort(&level, &cfg.reasoning_effort);
                        // Direkt an den laufenden Task weitergeben: ein Wechsel mitten in der
                        // Aufgabe galt bislang erst ab der nächsten (der Client bekam die
                        // Stufe beim Task-Start und behielt sie).
                        crate::api::client::setze_stufe_live(&cfg.reasoning_effort);
                    }
                    if let Some(p) = compact_percent {
                        cfg.compact_percent = p.clamp(30, 95);
                    }
                    if let Some(url) = embedding_api_base {
                        cfg.embedding_api_base = url;
                    }
                    if let Err(e) = cfg.save() {
                        warn!("Konfiguration konnte nicht gespeichert werden: {e}");
                    }
                    cfg.compact_percent
                };
                // Geänderten Prozentsatz sofort anwenden (n_ctx vom Verbindungsstart).
                if let Some(n_ctx) = server_ctx {
                    let threshold =
                        crate::conversation::threshold_for_context(n_ctx, effective_percent);
                    conversation.lock().unwrap().set_compact_threshold(threshold);
                    info!("Verdichtungsschwelle aktualisiert: ~{threshold} Tokens ({effective_percent} % von {n_ctx})");
                }
                let _ = msg_tx.send(BackendMsg::ConfigSaved);
            }

            ElectronMsg::GetSkills => {
                let skills = crate::skills::list_skills()
                    .into_iter()
                    .filter_map(|name| {
                        crate::skills::read_skill(&name).map(|content| SkillEntry { name, content })
                    })
                    .collect();
                let _ = msg_tx.send(BackendMsg::Skills { skills });
            }

            ElectronMsg::FetchModels { api_key } => {
                let tx = msg_tx.clone();
                tokio::spawn(async move {
                    match crate::openrouter::fetch_models(&api_key).await {
                        Ok(models) => {
                            let _ = tx.send(BackendMsg::Models { models });
                        }
                        Err(e) => {
                            let _ = tx.send(BackendMsg::Error {
                                id: "models".to_string(),
                                message: format!("Modelle konnten nicht geladen werden: {e}"),
                            });
                        }
                    }
                });
            }

            ElectronMsg::Chat { id, text, plan_mode, skill } => {
                // An alle IPC-Clients spiegeln, BEVOR der Task startet — sonst sieht ein
                // zweiter verbundener Client (Analyse-Tool/Sniffer) nie den Prompt-Text,
                // nur die Antwort-Ereignisse danach.
                let _ = msg_tx.send(BackendMsg::ChatEcho {
                    id: id.clone(),
                    text: text.clone(),
                });
                let config = build_runtime_config(&base_config, &live_config.lock().unwrap());
                start_chat_task(
                    id, text, config, workspace.clone(), msg_tx.clone(),
                    approvals.clone(), conversation.clone(), memory.clone(),
                    passwords.clone(), sudo_password.clone(), questions.clone(),
                    einsprueche.clone(), running_tasks.clone(), plan_mode,
                    task_abort_flags.clone(), skill,
                    true,
                ).await;
            }

            ElectronMsg::Approve { id, approved } => {
                let sender = approvals.lock().unwrap().remove(&id);
                match sender {
                    Some(tx) => { let _ = tx.send(approved); }
                    None => warn!("Keine ausstehende Genehmigung für Task {id}"),
                }
            }

            ElectronMsg::Password { id, value } => {
                let sender = passwords.lock().unwrap().remove(&id);
                match sender {
                    Some(tx) => { let _ = tx.send(value); }
                    None => warn!("Keine ausstehende Passwort-Anfrage für Task {id}"),
                }
            }

            ElectronMsg::Answer { id, value } => {
                let sender = questions.lock().unwrap().remove(&id);
                match sender {
                    Some(tx) => { let _ = tx.send(value); }
                    None => warn!("Keine ausstehende Frage für Task {id}"),
                }
            }

            ElectronMsg::Inject { id, text } => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    // Leer gelassenes Eingabefeld ist keine Einsprache: kein leerer Turn im
                    // Verlauf, keine Meldung an die Oberfläche.
                    warn!("Einspruch ohne Text ignoriert (Task {id})");
                } else {
                    // Ziel ist der Task, der in diesem Fenster gerade läuft. Die gemeldete ID
                    // ist oft die des vorigen Tasks: bei einer automatischen Neuzündung läuft
                    // der Nachfolger unter einer anderen ID, und eine zweite Aufgabe neben ihm
                    // wäre genau das, was der Nutzer mit der Einsprache vermeiden will.
                    let laufende: Vec<String> = running_tasks.lock().unwrap().keys().cloned().collect();
                    let ziel = if laufende.contains(&id) {
                        Some(id.clone())
                    } else if laufende.len() == 1 {
                        info!("Einspruch gilt dem laufenden Task {ziel} (gemeldet wurde {id})", ziel = laufende[0]);
                        Some(laufende[0].clone())
                    } else {
                        None
                    };
                    match ziel {
                        Some(ziel) => {
                            // Der Task läuft noch: einreihen und warten lassen. Der Runner
                            // setzt den Satz an der Runden-Grenze ein — der gerade laufende
                            // Schritt wird nicht angefasst, deshalb gibt es hier auch keine
                            // Antwort an die Oberfläche.
                            einsprueche.lock().unwrap().entry(ziel.clone()).or_default().push(text.clone());
                            info!("Einspruch eingereiht: id={ziel}");
                        }
                        None => {
                            // Es läuft kein Task, dem sich der Satz daneben stellen könnte:
                            // er wird eine ganz normale neue Aufgabe — derselbe Weg wie unten
                            // bei Chat, nur ohne Plan-Modus und ohne Skill. Eigene ID, damit
                            // die Oberfläche die Aufgabe als solche erkennt (Stopp-Knopf).
                            let nach_id = format!("{id}-einspruch");
                            let _ = msg_tx.send(BackendMsg::ChatEcho {
                                id: nach_id.clone(),
                                text: text.clone(),
                            });
                            let config = build_runtime_config(&base_config, &live_config.lock().unwrap());
                            start_chat_task(
                                nach_id, text, config, workspace.clone(), msg_tx.clone(),
                                approvals.clone(), conversation.clone(), memory.clone(),
                                passwords.clone(), sudo_password.clone(), questions.clone(),
                                einsprueche.clone(), running_tasks.clone(), false,
                                task_abort_flags.clone(), None, false,
                            ).await;
                        }
                    }
                }
            }

            ElectronMsg::Cancel { id } => {
                let _ = approvals.lock().unwrap().remove(&id);
                let _ = questions.lock().unwrap().remove(&id);
                // Eine wartende Einsprache darf nicht in den nächsten Task hinüberwandern:
                // Stopp heißt "diese Aufgabe nicht weitermachen", und eine automatische
                // Neuzündung mit dem Satz des Nutzers wäre genau das Gegenteil davon. Der
                // Satz steht schon als Blase im Chat-Fenster, also ist er nicht verloren.
                let _ = einsprueche.lock().unwrap().remove(&id);
                // Ausstehende Passwort-Anfrage ebenfalls schließen: sonst steht der Runner
                // bis zu seinem Timeout da und der Abbruch erreicht ihn nicht.
                let _ = passwords.lock().unwrap().remove(&id);
                // Markiert, dass die nächste Nutzernachricht auf einen
                // manuellen Abbruch folgt — siehe Runner::new für die
                // Sonderbehandlung dieses Falls.
                crate::agent::fact_store::FactStore::mark_cancelled(&workspace);
                // Sofort setzen, BEVOR der Task abgebrochen wird: ein laufender
                // run_shell-Aufruf blockiert synchron und kann erst an dieser Stelle
                // (nicht per JoinHandle::abort()) zum Kill des Kindprozesses bewegt werden.
                if let Some(flag) = task_abort_flags.lock().unwrap().get(&id) {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                // Handle bewusst stehen lassen, nicht entfernen: der Runner meldet sich am
                // Ende selbst ab (siehe start_chat_task), und der Watchdog unten braucht den
                // Eintrag, um zu sehen, ob der Task sich abgemeldet hat oder nicht.
                let running = running_tasks.lock().unwrap().contains_key(&id);
                if running {
                    // Nicht mehr hart abwürgen. Der Runner sieht das Flag an seinen Prüfpunkten
                    // (Schleifenanfang, nach der Modell-Antwort, im Modell-Stream) und beendet
                    // den Task über denselben Abschluss-Pfad wie eine normale Antwort —
                    // Denk-Sätze im FactStore und der assistant-Turn im Verlauf blieben so
                    // erhalten, beides fiel beim harten Abbruch kommentarlos weg.
                    let watchdog_id = id.clone();
                    let watchdog_tasks = running_tasks.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_secs(CANCEL_GRACE_SECS)).await;
                        // Immer noch im Register: der Runner hat an keinem Prüfpunkt
                        // reagiert und hängt vermutlich in einem blockierenden Aufruf.
                        if let Some(h) = watchdog_tasks.lock().unwrap().remove(&watchdog_id) {
                            warn!(
                                "Task hat den Abbruch nach {CANCEL_GRACE_SECS}s nicht erreicht \
                                 (hängt in einem blockierenden Aufruf) — hart abgewürgt"
                            );
                            h.abort();
                        }
                    });
                    // Die einzige Done-Meldung für diesen Task: der Runner schickt seine
                    // bei einem Abbruch bewusst nicht (siehe `finish_cancelled`), sonst
                    // stünde "Abgebrochen." zweimal im Chat.
                    let _ = msg_tx.send(BackendMsg::Done {
                        id,
                        text: crate::agent::runner::CANCELLED_MESSAGE.to_string(),
                    });
                }
                info!("Task abgebrochen");
            }

            ElectronMsg::ClearHistory => {
                // Erst alle laufenden Tasks abbrechen und von Horst gestartete
                // Hintergrundprozesse beenden — sonst arbeitet ein Task, der vor der
                // Löschung gestartet wurde, unbemerkt in seiner eigenen Schleife weiter
                // und meldet sich später mit Ergebnissen zu einer Aufgabe, die im
                // (jetzt geleerten) Verlauf gar nicht mehr existiert. Live beobachtet
                // am 2026-07-11: ein Task lief nach "Verlauf löschen" munter weiter.
                approvals.lock().unwrap().clear();
                questions.lock().unwrap().clear();
                // Eingereihte Einsprüche ebenfalls fallen lassen: sonst würde einer nach der
                // Löschung als neue Aufgabe auf einen Verlauf losgelassen, den es nicht mehr gibt.
                einsprueche.lock().unwrap().clear();
                let ids: Vec<String> = task_abort_flags.lock().unwrap().keys().cloned().collect();
                for id in &ids {
                    if let Some(flag) = task_abort_flags.lock().unwrap().get(id) {
                        flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                // Hier bleibt der harte Abbruch (anders als bei `Cancel` unten): der
                // Gesprächsverlauf wird direkt danach gelöscht, ein kooperativer Abschluss
                // nach dem Vorbild von `finish_cancelled` würde ihn gerade wieder beschreiben
                // — der Nutzer will genau das nicht.
                for id in ids {
                    let handle = running_tasks.lock().unwrap().remove(&id);
                    if let Some(h) = handle {
                        h.abort();
                    }
                }
                crate::shell::background::cleanup_background_tasks();

                {
                    let mut c = conversation.lock().unwrap();
                    c.clear();
                    let _ = c.save();
                }
                info!("Gesprächsverlauf gelöscht, laufende Tasks und Hintergrundprozesse beendet");
                let _ = msg_tx.send(BackendMsg::HistoryCleared);
            }
        }
    }

    sink_task.abort();
    info!("Verbindung geschlossen");
}

// ── Hilfsfunktionen ───────────────────────────────────────────────────────────

/// Wird der automatisch neu angestoßenen Nachricht vorangestellt, nachdem ein Task
/// ehrlich aufgegeben hat (siehe unten). Ausformuliert statt nur den alten Text
/// wortgleich zu wiederholen — der Verlauf ist zwar durch compact_after_give_up
/// bereits bereinigt, aber die explizite Formulierung stößt einen wirklich frischen
/// Denkvorgang an, statt bloß denselben (zuvor gescheiterten) Prompt erneut zu senden.
const AUTO_REIGNITE_PREFIX: &str = "Neuer Versuch, gründlich von vorne: ";

/// Wie lange ein abgebrochener Task Zeit hat, sich selbst abzumelden, bevor `Cancel` ihn
/// hart abwürgt (siehe `ElectronMsg::Cancel`). So lang ein Prüfpunkt im Runner höchstens
/// auf sich warten lassen darf: eine Modell-Antwort wird im Stream selbst abgebrochen, ein
/// `run_shell` killt seinen Kindprozess über dasselbe Flag, eine ausstehende Genehmigung
/// oder Rückfrage wird durch das Entfernen ihres Senders sofort erledigt.
const CANCEL_GRACE_SECS: u64 = 20;

/// Startet einen Task exakt wie eine Chat-Nachricht aus der Electron-UI: Text in
/// die persistente Conversation eintragen, Runner erzeugen, in running_tasks
/// verfolgen. Wird sowohl vom WebSocket-Handler (ElectronMsg::Chat) als auch vom
/// D-Bus-Dienst (SendTask) aufgerufen — beide laufen dadurch durch dieselbe
/// Pipeline (Genehmigungsdialog, Gesprächsverlauf, UI-Sichtbarkeit über msg_tx).
///
/// `auto_retry`: erlaubt EINE automatische Neuzündung, falls der Task ehrlich mit
/// RETRY_IGNORED_MESSAGE aufgibt (siehe Runner::run/gave_up) — der Nutzer muss die
/// Aufgabe dann nicht selbst neu abschicken. Live beobachtet 2026-07-10: der Nutzer
/// wollte genau das ("der muss neu gezündet werden, von alleine"). Die Rekursion
/// selbst läuft mit `auto_retry=false`, damit maximal EIN automatischer Neuversuch
/// pro ursprünglicher Anfrage passiert, keine Kettenreaktion.
///
/// Gibt ein gebox'tes Future zurück (statt `async fn` direkt), weil die Funktion
/// sich selbst rekursiv aufruft — ohne Boxing kann der Compiler die (unendlich
/// verschachtelte) Größe des Rückgabetyps nicht bestimmen. `workspace` ist bewusst
/// `PathBuf` (nicht `&Path`) statt einer Referenz, damit das zurückgegebene Future
/// vollständig `'static` ist (nötig für `tokio::spawn`, das den rekursiven Aufruf
/// selbst wieder in einen `tokio::spawn` einbettet).
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_chat_task(
    id: String,
    text: String,
    config: AppConfig,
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
    plan_mode: bool,
    task_abort_flags: TaskAbortMap,
    skill: Option<String>,
    auto_retry: bool,
) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async move {
        // User-Turn in den persistenten Verlauf eintragen + speichern.
        // Der Runner liest den Verlauf danach selbst aus der Conversation.
        {
            let mut c = conversation.lock().unwrap();
            c.push_user(&text);
            let _ = c.save();
            info!("Chat-Anfrage: id={id}, Verlauf={} Turns", c.turns.len());
        }

        let task_abort = Arc::new(std::sync::atomic::AtomicBool::new(false));
        task_abort_flags.lock().unwrap().insert(id.clone(), task_abort.clone());

        // Für die mögliche automatische Neuzündung vorher sichern — Runner::new
        // konsumiert config/skill/approvals/conversation/memory/passwords/
        // sudo_password/questions/einsprueche gleich per Wert.
        let retry_config = config.clone();
        let retry_skill = skill.clone();
        let retry_workspace = workspace.clone();
        let retry_approvals = approvals.clone();
        let retry_conversation = conversation.clone();
        let retry_memory = memory.clone();
        let retry_passwords = passwords.clone();
        let retry_sudo_password = sudo_password.clone();
        let retry_questions = questions.clone();
        let retry_einsprueche = einsprueche.clone();
        // Aufräumen braucht eigenen Griff: Runner::new konsumiert einsprueche per Wert.
        let einsprueche_cleanup = einsprueche.clone();
        let retry_running_tasks = running_tasks.clone();

        let runner = match Runner::new(
            id.clone(),
            config,
            &workspace,
            msg_tx.clone(),
            approvals,
            conversation,
            memory,
            passwords,
            sudo_password,
            questions,
            einsprueche,
            plan_mode,
            task_abort,
            skill,
            auto_retry,
        ).await {
            Ok(r) => r,
            Err(e) => {
                task_abort_flags.lock().unwrap().remove(&id);
                let _ = msg_tx.send(BackendMsg::Error {
                    id,
                    message: format!("Runner konnte nicht gestartet werden: {e}"),
                });
                return;
            }
        };

        let running_tasks_cleanup = running_tasks.clone();
        let task_abort_flags_cleanup = task_abort_flags;
        let id_cleanup = id.clone();
        let handle = tokio::spawn(async move {
            let gave_up = runner.run().await;
            running_tasks_cleanup.lock().unwrap().remove(&id_cleanup);
            task_abort_flags_cleanup.lock().unwrap().remove(&id_cleanup);

            // Was beim Task-Ende noch in der Warteschlange steht, hat seinen Rundenrand nie
            // erlebt: der Task ist in seiner letzten Runde geendet, während der Satz kam.
            // So eine Einsprache darf nicht einfach verschwinden — sie wird eine normale
            // neue Aufgabe. (Nach einem Stopp-Klick ist die Karte schon leer, siehe Cancel.)
            let nachtrag = einsprueche_cleanup.lock().unwrap().remove(&id_cleanup).unwrap_or_default();

            if gave_up && auto_retry {
                let retry_id = format!("{id_cleanup}-auto");
                // Die Korrektur des Nutzers gehört zu diesem Neuversuch dazu: sonst läuft
                // Horst genau in den Fehler zurück, vor dem der Nutzer gewarnt hat.
                let retry_text = if nachtrag.is_empty() {
                    format!("{AUTO_REIGNITE_PREFIX}{text}")
                } else {
                    format!(
                        "{AUTO_REIGNITE_PREFIX}{text}\n\nEinspruch des Nutzers: {}",
                        nachtrag.join("\n")
                    )
                };
                let _ = msg_tx.send(BackendMsg::ChatEcho {
                    id: retry_id.clone(),
                    text: retry_text.clone(),
                });
                start_chat_task(
                    retry_id, retry_text, retry_config, retry_workspace, msg_tx,
                    retry_approvals, retry_conversation, retry_memory, retry_passwords,
                    retry_sudo_password, retry_questions, retry_einsprueche,
                    retry_running_tasks, plan_mode,
                    task_abort_flags_cleanup.clone(), retry_skill, false,
                ).await;
            } else if !nachtrag.is_empty() {
                // Der Task war ganz normal fertig. Der Satz bekommt eine eigene Aufgabe —
                // ohne Plan-Modus und ohne Skill des vorigen Tasks, die galten dessen Nachricht.
                let nach_id = format!("{id_cleanup}-einspruch");
                let nach_text = nachtrag.join("\n");
                let _ = msg_tx.send(BackendMsg::ChatEcho {
                    id: nach_id.clone(),
                    text: nach_text.clone(),
                });
                start_chat_task(
                    nach_id, nach_text, retry_config, retry_workspace, msg_tx,
                    retry_approvals, retry_conversation, retry_memory, retry_passwords,
                    retry_sudo_password, retry_questions, retry_einsprueche,
                    retry_running_tasks, false,
                    task_abort_flags_cleanup.clone(), None, false,
                ).await;
            }
        });
        running_tasks.lock().unwrap().insert(id, handle);
    })
}

/// Baut die effektive Laufzeit-Config aus Basis-Config + Live-Einstellungen.
/// Lokal und OpenRouter sind vollständig getrennt: kein Feld des einen Modus
/// sickert je in den anderen — ein Moduswechsel kann daher den jeweils anderen
/// Modus nicht kaputt machen.
pub(crate) fn build_runtime_config(base: &AppConfig, live: &HorstConfig) -> AppConfig {
    let mut cfg = base.clone();

    if live.mode == "openrouter" {
        cfg.api_base = "https://openrouter.ai".to_string();
        cfg.api_path = "/api/v1/chat/completions".to_string();
        cfg.api_key = if live.openrouter_api_key.is_empty() { None } else { Some(live.openrouter_api_key.clone()) };
        cfg.model = if live.openrouter_model.is_empty() { None } else { Some(live.openrouter_model.clone()) };
    } else {
        // Lokaler Modus (llama.cpp) — braucht in der Regel keinen API-Key.
        if !live.local_api_base.is_empty() {
            cfg.api_base = live.local_api_base.clone();
        }
        cfg.api_key = None;
        cfg.model = if live.local_model.is_empty() { None } else { Some(live.local_model.clone()) };
    }

    // Embedding-Adresse ist von Chat-Modus/-Umschalten unabhängig — eine feste
    // Infrastruktur-Adresse, kein Teil von local/openrouter.
    if !live.embedding_api_base.is_empty() {
        cfg.embedding_api_base = live.embedding_api_base.clone();
    }

    // Temperatur-Override (None = Server entscheidet)
    cfg.temperature = live.temperature;
    cfg.top_p = live.top_p;
    cfg.top_k = live.top_k;
    cfg.reasoning_effort =
        crate::api::client::normalize_reasoning_effort(&live.reasoning_effort, "medium");

    cfg
}
