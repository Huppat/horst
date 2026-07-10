/// Horst Agent Runner — führt einen einzelnen Chat-Task durch.
///
/// Dieses Modul enthält die Orchestrierung (Lebenszyklus, Chat-Schleife, Verdichtung,
/// Schleifen-Erkennung, Tool-Dispatch). Die einzelnen Werkzeuge liegen in eigenen
/// Untermodulen (web_tools, fs_tools, memory_tools, system_tools, vision_tools,
/// shell_tools) als weitere `impl Runner`-Blöcke.

mod action_tracker;
mod fs_tools;
mod gui_tools;
mod interaction_tools;
mod memory_tools;
mod plan;
mod shell_tools;
mod syntax_check;
mod system_tools;
mod validate;
mod vision_tools;
mod web_tools;

use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use tracing::warn;

use crate::agent::history::ModelHistory;
use crate::agent::tools;
use crate::api::client::LlmClient;
use crate::api::types::UsageInfo;
use crate::api::types::{ToolCall, WireMessage};
use crate::config::AppConfig;
use crate::conversation::Conversation;
use crate::ipc::BackendMsg;
use crate::memory::Memory;
use crate::net::NetworkPolicy;

pub type ApprovalMap = Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>;
/// Persistenter Gesprächsverlauf, geteilt über die Verbindung.
pub type ConversationLog = Arc<Mutex<Conversation>>;
/// Langzeit-Gedächtnis, geteilt über die Verbindung.
pub type MemoryStore = Arc<Mutex<Memory>>;
/// Ausstehende sudo-Passwort-Anfragen (task_id → Empfänger), analog zu ApprovalMap.
pub type PasswordMap = Arc<Mutex<HashMap<String, oneshot::Sender<String>>>>;
/// Das für diese Sitzung gemerkte sudo-Passwort (nur im Speicher, nicht auf Platte).
pub type SudoPassword = Arc<Mutex<Option<String>>>;
/// Ausstehende frage_nutzer-Anfragen: task_id → Empfänger für die Antwort.
pub type QuestionMap = Arc<Mutex<HashMap<String, oneshot::Sender<String>>>>;
/// Task-gebundenes Abbruch-Flag (task_id → Flag): wird beim "Stopp"-Klick auf
/// `true` gesetzt, damit ein laufender run_shell-Befehl (blockierend, kein
/// `.await`) sofort gekillt wird, statt erst auf sein Timeout zu warten.
pub type TaskAbortMap = Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>;

/// Kurze Kennung (Pfad/URL) für Werkzeuge, deren Ausgabe im Chat lang werden kann.
/// `None` heißt: normale, unmittelbare Anzeige in der UI (kein Einklappen).
fn tool_display_label(name: &str, args: &serde_json::Value) -> Option<String> {
    let field = match name {
        "read_file" | "list_dir" | "search_files" | "search_in_files" => "path",
        "read_url" => "url",
        "click_link" => "target",
        _ => return None,
    };
    args[field].as_str().map(|s| s.to_string())
}

/// Erkennt, ob ein Werkzeug innerhalb der letzten Aufrufe wiederholt gescheitert ist —
/// unabhängig von exakter Aufeinanderfolge (im Gegensatz zum ActionTracker). Das ist der
/// eigentliche Fix für den Kontextüberlauf vom 2026-07-01: `run_shell` scheiterte immer
/// wieder mit leeren Argumenten, aber zwischendurch lagen echte, unterschiedliche Aufrufe —
/// ein rein konsekutiver Zähler setzt sich dabei jedes Mal zurück und greift nie.
/// Gibt den Namen des betroffenen
/// Werkzeugs zurück, wenn die Schwelle im Fenster erreicht ist.
fn is_repeated_tool_failure(recent_failed: &[String]) -> Option<&str> {
    let tail_start = recent_failed.len().saturating_sub(FAILURE_WINDOW);
    let tail = &recent_failed[tail_start..];
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for name in tail {
        *counts.entry(name.as_str()).or_insert(0) += 1;
    }
    counts.into_iter().find(|(_, c)| *c >= FAILURE_THRESHOLD).map(|(name, _)| name)
}

/// Fenstergröße und Schwelle für die Häufigkeits-basierte Fehlschlag-Erkennung.
const FAILURE_WINDOW: usize = 10;
const FAILURE_THRESHOLD: usize = 4;
/// Wie oft pro Task angestupst wird, bevor der Task ehrlich aufgibt.
const MAX_TOOL_FAILURE_NUDGES: usize = 2;

/// Ehrliche Meldung, wenn die Antwort trotz stillem Neuversuch weiter leer bleibt.
const EMPTY_STUCK_MESSAGE: &str = "Meine letzte Antwort kam leer zurück und ich komme so \
    nicht weiter. Versuch es bitte nochmal oder sag mir, wie ich weitermachen soll.";

/// Anweisung, die bei aktiviertem Plan-Modus für den ganzen Task an die System-
/// Nachricht angehängt wird (temporary_instruction, wie plan_reminder).
const PLAN_MODE_INSTRUCTION: &str = "Der Nutzer hat den Plan-Modus für diese \
    Aufgabe aktiviert: Stelle ZUERST mehrere gezielte Klärungsfragen über \
    frage_nutzer, eine nach der anderen (Ziel, Einschränkungen, \
    Erfolgskriterium) — nicht alle auf einmal. Schlage danach kurz deinen \
    Ansatz vor und hol dir eine Bestätigung. Rufe ERST DANACH setze_plan auf \
    und beginne mit der Umsetzung.";

/// Einmaliger Hinweis für die erste Runde eines Tasks, wenn die letzte Antwort des
/// vorigen Tasks mit einem Fragezeichen endete — der Nutzer antwortet darauf oft nur
/// kurz ("ja"), und ohne diesen Anstoß behauptet das Modell gern einen Erfolg, statt
/// die zuvor vorgeschlagene Aktion tatsächlich per Werkzeug auszuführen.
const PENDING_QUESTION_INSTRUCTION: &str = "Deine letzte Antwort im vorigen Task endete \
    mit einer Frage an den Nutzer. Diese Nachricht ist vermutlich seine Antwort darauf. \
    Falls das eine Zustimmung zu einer vorgeschlagenen Aktion ist: führe sie JETZT mit \
    einem echten Werkzeug-Aufruf aus. Melde eine Aktion niemals als erledigt, ohne sie \
    in genau dieser Antwort per Werkzeug ausgeführt zu haben.";

/// Einmaliger Retry, wenn trotz PENDING_QUESTION_INSTRUCTION wieder kein Werkzeug
/// aufgerufen wurde — rein technisch geprüft (tool_calls leer), kein Wortlaut-Raten.
const PENDING_QUESTION_RETRY_INSTRUCTION: &str =
    "Du hast kein Werkzeug aufgerufen. Tu es jetzt WIRKLICH!";

/// Einmaliger Retry, wenn ein Task bisher noch KEIN einziges Werkzeug aufgerufen hat
/// und die Antwort trotzdem als fertig durchgehen würde — z.B. eine Aktion melden,
/// ohne sie ausgeführt zu haben. Rein technisch geprüft (noch nie ein Tool-Call in
/// diesem Task), kein Raten am Wortlaut der Antwort.
const NO_TOOL_USED_RETRY_INSTRUCTION: &str =
    "Du hast in diesem Task noch kein einziges Werkzeug aufgerufen, meldest aber \
    offenbar eine erledigte Aktion. Führe sie jetzt WIRKLICH mit einem echten \
    Werkzeug-Aufruf aus, bevor du antwortest.";

/// Obergrenzen für die Aktions-Zusammenfassung am Task-Ende. Großzügig bemessen
/// (Kontextfenster von 143k+ Tokens macht die alten, knappen Werte unnötig).
const ACTION_SUMMARY_MAX_ITEMS: usize = 50;
const ACTION_COMMAND_MAX_CHARS: usize = 500;
const ACTION_FILE_MAX_CHARS: usize = 500;

/// Baut die kompakte Aktions-Zusammenfassung, die ans Task-Ende in die persistente
/// Conversation geschrieben wird (NICHT an die UI). Damit weiß der nächste Task, welche
/// Dateien angefasst und welche Befehle ausgeführt wurden — der finale Antworttext
/// allein verliert diese Information. `None`, wenn nichts protokolliert wurde.
fn action_summary(files: &[String], commands: &[String]) -> Option<String> {
    if files.is_empty() && commands.is_empty() {
        return None;
    }

    fn list(items: &[String], max_item_chars: usize) -> String {
        let shown: Vec<String> = items
            .iter()
            .take(ACTION_SUMMARY_MAX_ITEMS)
            .map(|s| {
                let mut s: String = s.chars().take(max_item_chars).collect();
                if s.chars().count() == max_item_chars {
                    s.push('…');
                }
                s
            })
            .collect();
        let mut out = shown.join(", ");
        if items.len() > ACTION_SUMMARY_MAX_ITEMS {
            out.push_str(&format!(" (+{} weitere)", items.len() - ACTION_SUMMARY_MAX_ITEMS));
        }
        out
    }

    let mut parts = Vec::new();
    if !files.is_empty() {
        parts.push(format!("Dateien geschrieben/geändert: {}", list(files, ACTION_FILE_MAX_CHARS)));
    }
    if !commands.is_empty() {
        parts.push(format!("Befehle ausgeführt: {}", list(commands, ACTION_COMMAND_MAX_CHARS)));
    }
    Some(format!("[Aktionen dieses Tasks — {}]", parts.join("; ")))
}

pub struct Runner {
    task_id: String,
    client: LlmClient,
    history: ModelHistory,
    workspace: std::path::PathBuf,
    config: AppConfig,
    tx: tokio::sync::broadcast::Sender<BackendMsg>,
    approvals: ApprovalMap,
    conv: ConversationLog,
    memory: MemoryStore,
    passwords: PasswordMap,
    sudo_password: SudoPassword,
    questions: QuestionMap,
    /// Aktueller Arbeitsplan (per setze_plan gesetzt), task-gebunden.
    current_plan: Option<plan::TaskPlan>,
    /// Hinweis bei wiederholtem Werkzeug-Fehlschlag — wird EINMALIG an die nächste
    /// Anfrage angehängt (wie plan_reminder), nie als gefälschte user-Nachricht.
    pending_tool_failure_note: Option<String>,
    /// Hinweis, wenn der Task bisher noch kein Werkzeug benutzt hat und die Antwort
    /// trotzdem als fertig gelten würde — EINMALIG angehängt, wie pending_tool_failure_note.
    pending_no_tool_note: Option<String>,
    /// Anweisung für den Plan-Modus (Nutzer hat den Button aktiviert) — bleibt für
    /// den ganzen Task gesetzt, bis setze_plan aufgerufen wird (siehe plan.rs).
    plan_mode_instruction: Option<String>,
    /// Anweisung für eine per Dropdown erzwungene Anleitung (Nutzer hat vor dem
    /// Senden einen Skill gewählt) — bleibt wie plan_mode_instruction für den
    /// ganzen Task gesetzt, damit sie nicht in der Verlaufs-History versickert.
    forced_skill_instruction: Option<String>,
    /// Einmalig für die erste Runde gesetzt, wenn die letzte Antwort des vorigen Tasks
    /// mit '?' endete (siehe PENDING_QUESTION_INSTRUCTION) — danach per `.take()` geleert.
    pending_question_instruction: Option<String>,
    /// Offene Browser-Session für Websuche/Seiten lesen/Klicken — bleibt über
    /// mehrere Werkzeugaufrufe hinweg offen (ein Fenster pro Task statt pro Aufruf)
    /// und wird beim Task-Ende automatisch geschlossen (Drop for BrowserSession).
    browser_session: Option<crate::web::BrowserSession>,
    /// Wird beim "Stopp"-Klick von außen (ipc.rs Cancel-Handler) auf `true` gesetzt —
    /// von run_shell geprüft, um einen laufenden Befehl sofort zu killen.
    task_abort: Arc<std::sync::atomic::AtomicBool>,
    /// Usage der letzten Runde — wird am Task-Ende als einzige USAGE-Meldung gesendet.
    last_usage: Option<UsageInfo>,
}

/// Schwellen für den semantischen Gedächtnis-Abruf: Chat-Modell-Embeddings sind
/// verrauscht, deshalb konservativ. Maximal 3 Zusatz-Treffer, Gesamt-Deckel 5.
const SEMANTIC_RECALL_K: usize = 3;
const SEMANTIC_MIN_SIMILARITY: f32 = 0.5;
const RECALL_TOTAL_CAP: usize = 5;

impl Runner {
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        task_id: String,
        config: AppConfig,
        workspace: &Path,
        tx: tokio::sync::broadcast::Sender<BackendMsg>,
        approvals: ApprovalMap,
        conv: ConversationLog,
        memory: MemoryStore,
        passwords: PasswordMap,
        sudo_password: SudoPassword,
        questions: QuestionMap,
        plan_mode: bool,
        task_abort: Arc<std::sync::atomic::AtomicBool>,
        skill: Option<String>,
    ) -> Result<Self> {
        // Tool-Definitionen und Validierung müssen synchron bleiben.
        validate::check_exhaustivity();

        let api_url = format!("{}{}", config.api_base, config.api_path);
        let client = LlmClient::new(
            api_url,
            config.api_key.clone(),
            config.model.clone(),
            config.temperature,
            config.top_p,
            config.top_k,
            10,
            NetworkPolicy::new(config.whitelist.clone(), config.blacklist.clone()),
            workspace,
        )?;

        // Verlauf + Gedächtnis-Index aus dem geteilten Zustand lesen. Der aktuelle
        // User-Turn wurde von ipc.rs bereits an die Conversation angehängt.
        let (summary, turns, action_notes) = {
            let c = conv.lock().unwrap();
            // Turns ohne Aktions-Protokolle (Nachahmungs-Gefahr); die Aktionen selbst
            // gehen als Notizen in den System-Prompt.
            (c.summary.clone(), c.turns_for_model(), c.recent_action_notes(5))
        };

        // Auto-Recall: zur aktuellen Nutzernachricht passende Gedächtnis-Einträge im
        // Volltext in den System-Prompt injizieren — das Modell muss nicht selbst an
        // erinnere_dich denken (kleine Modelle tun das praktisch nie).
        let current_user_text = turns
            .iter()
            .rev()
            .find(|t| t.role == "user")
            .and_then(|t| t.content.clone())
            .unwrap_or_default();
        let (titles, mut recalled) = {
            let m = memory.lock().unwrap();
            (m.titles(), m.recall_for_task(&current_user_text))
        };

        // Endete die letzte Antwort des VORIGEN Tasks mit einer Frage? Dann ist diese
        // Nutzer-Nachricht vermutlich nur eine kurze Antwort darauf (z.B. "ja") — siehe
        // PENDING_QUESTION_INSTRUCTION. Der letzte Turn ist immer die aktuelle
        // Nutzernachricht selbst, also den davor liegenden Assistenten-Turn suchen.
        let last_answer_was_question = turns
            .iter()
            .rev()
            .skip(1)
            .find(|t| t.role == "assistant")
            .and_then(|t| t.content.as_deref())
            .is_some_and(|c| c.trim_end().ends_with('?'));

        // Semantischer Zusatz-Abruf über Embeddings (Mutex nie über await halten).
        // Liefert der Server keine Embeddings (kein --embeddings-Flag, OpenRouter),
        // bleibt es still beim Stichwort-Abruf.
        if let Some(query_emb) =
            crate::api::embeddings::embed(&config.api_base, &current_user_text).await
        {
            let semantic = memory.lock().unwrap().recall_semantic(
                &query_emb,
                SEMANTIC_RECALL_K,
                SEMANTIC_MIN_SIMILARITY,
            );
            for entry in semantic {
                if recalled.len() >= RECALL_TOTAL_CAP {
                    break;
                }
                if !recalled.iter().any(|r| r.title == entry.title) {
                    recalled.push(entry);
                }
            }
        }

        let skill_names = crate::skills::list_skills();
        let system = tools::system_prompt(&titles, &recalled, &action_notes, &skill_names);
        let history = ModelHistory::with_history(system, &summary, turns);

        Ok(Self {
            task_id,
            client,
            history,
            workspace: workspace.to_path_buf(),
            config,
            tx,
            approvals,
            conv,
            memory,
            passwords,
            sudo_password,
            questions,
            current_plan: None,
            pending_tool_failure_note: None,
            pending_no_tool_note: None,
            plan_mode_instruction: if plan_mode {
                Some(PLAN_MODE_INSTRUCTION.to_string())
            } else {
                None
            },
            forced_skill_instruction: skill.as_deref().and_then(|name| {
                crate::skills::read_skill(name).map(|content| {
                    format!(
                        "Der Nutzer hat für diese Aufgabe ausdrücklich die Anleitung \
                        \"{name}\" ausgewählt — befolge sie verbindlich:\n\n{content}"
                    )
                })
            }),
            pending_question_instruction: if last_answer_was_question {
                Some(PENDING_QUESTION_INSTRUCTION.to_string())
            } else {
                None
            },
            browser_session: None,
            task_abort,
            last_usage: None,
        })
    }

    /// Faltet die ältesten Turns per KI in die rollierende Zusammenfassung, wenn der
    /// Verlauf zu lang geworden ist. Bei einem KI-Fehler bleibt alles unverändert.
    /// Sendet in JEDEM Fall (Erfolg wie Fehlschlag) ein `CompactionEvent` über IPC —
    /// vorher war dieser Vorgang für einen Client komplett unsichtbar, obwohl genau
    /// hier dasselbe schwache lokale Modell, das wir ohnehin misstrauisch beobachten,
    /// entscheidet was aus dem Verlauf erhalten bleibt.
    async fn maybe_compact(&self) {
        let (old_turns, existing, tokens_before, folded_turns) = {
            let c = self.conv.lock().unwrap();
            if !c.needs_compaction() {
                return;
            }
            // Dieselbe älteste Hälfte, die take_oldest_for_compaction gleich entfernt.
            let n = (c.turns.len() / 2).max(1);
            (c.turns[..n].to_vec(), c.summary.clone(), c.estimated_tokens(), n)
        };

        let Some(new_summary) = self.summarize(&existing, &old_turns).await else {
            let _ = self.tx.send(BackendMsg::CompactionEvent {
                id: self.task_id.clone(),
                folded_turns,
                tokens_before,
                tokens_after: tokens_before,
                old_summary: existing,
                new_summary: String::new(),
                failed: true,
            });
            return;
        };

        let mut c = self.conv.lock().unwrap();
        c.take_oldest_for_compaction();
        c.set_summary(new_summary.clone());
        let _ = c.save();
        let tokens_after = c.estimated_tokens();
        drop(c);

        let _ = self.tx.send(BackendMsg::CompactionEvent {
            id: self.task_id.clone(),
            folded_turns,
            tokens_before,
            tokens_after,
            old_summary: existing,
            new_summary,
            failed: false,
        });
    }

    /// Erzeugt per KI eine aktualisierte Zusammenfassung aus alter Summary + alten Turns.
    async fn summarize(&self, existing: &str, old_turns: &[WireMessage]) -> Option<String> {
        let mut convo = String::new();
        for t in old_turns {
            let who = if t.role == "user" { "Nutzer" } else { "Horst" };
            if let Some(c) = &t.content {
                convo.push_str(&format!("{who}: {c}\n"));
            }
        }
        let prompt = format!(
            "Bisherige Zusammenfassung:\n{existing}\n\nNeue Gesprächsabschnitte:\n{convo}\n\n\
            Fasse den bisherigen Verlauf zusammen. Behalte dabei konkret:\n\
            - Wichtige Entscheidungen und ihre Begründung\n\
            - Namen von Dateien, Befehlen, Programmen, Versionen — so genau wie im Verlauf angegeben\n\
            - Fehler und wie sie behoben wurden\n\
            - Den aktuellen Stand offener Aufgaben\n\
            Lass weg: Smalltalk, Höflichkeitsfloskeln, Wiederholungen, vollständige \
            Code-Schnipsel oder Dateiinhalte.\n\
            Gib nur die Zusammenfassung aus, ohne Einleitung."
        );
        let messages = vec![
            WireMessage::text("system", "Du fasst Gesprächsverläufe präzise zusammen — Fakten und Details gehen vor Kürze."),
            WireMessage::text("user", prompt),
        ];
        match self.client.chat_with_tools(messages, vec![], None, None).await {
            Ok(resp) => {
                let s = resp.content.unwrap_or_default().trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            }
            Err(e) => {
                warn!("Verdichtung fehlgeschlagen: {e}");
                None
            }
        }
    }

    /// Holt das sudo-Passwort: das gemerkte, oder fragt den Nutzer einmal danach
    /// (Dialog im Fenster) und merkt es sich für die restliche Sitzung.
    async fn ensure_sudo_password(&self) -> Option<String> {
        if let Some(pw) = self.sudo_password.lock().unwrap().clone() {
            return Some(pw);
        }

        let (tx, rx) = oneshot::channel::<String>();
        {
            let mut map = self.passwords.lock().unwrap();
            map.insert(self.task_id.clone(), tx);
        }
        if self.tx.send(BackendMsg::PasswordRequest { id: self.task_id.clone() }).is_err() {
            return None;
        }

        // Auf die Passwort-Eingabe warten (max 5 Minuten).
        let value = match tokio::time::timeout(std::time::Duration::from_secs(300), rx).await {
            Ok(Ok(v)) => v,
            _ => return None,
        };
        if value.is_empty() {
            return None; // Nutzer hat abgebrochen
        }
        *self.sudo_password.lock().unwrap() = Some(value.clone());
        Some(value)
    }

    /// Stellt dem Nutzer eine Frage und wartet auf seine Antwort (max. 10 Min.).
    /// Gibt `None` zurück, wenn der Nutzer abbricht oder die Zeit abläuft.
    /// Fragt den Nutzer und wartet auf die Antwort. Leere `options` = Freitext,
    /// sonst zeigt die UI eine wählbare Liste und liefert den gewählten Text.
    pub(super) async fn ask_user_choice(&self, question: &str, options: Vec<String>) -> Option<String> {
        let (tx, rx) = oneshot::channel::<String>();
        {
            let mut map = self.questions.lock().unwrap();
            map.insert(self.task_id.clone(), tx);
        }
        if self.tx.send(BackendMsg::QuestionRequest {
            id: self.task_id.clone(),
            question: question.to_string(),
            options,
        }).is_err() {
            return None;
        }
        match tokio::time::timeout(std::time::Duration::from_secs(600), rx).await {
            Ok(Ok(v)) if !v.is_empty() => Some(v),
            _ => None,
        }
    }

    /// Hauptschleife: LLM aufrufen, Tool-Calls abarbeiten, Antwort senden.
    pub async fn run(mut self) {
        if let Err(e) = self.run_inner().await {
            let _ = self.tx.send(BackendMsg::Error {
                id: self.task_id.clone(),
                message: format!("Interner Fehler: {e}"),
            });
        }
    }

    /// Der EINE gemeinsame Abschluss-Pfad für jeden Weg, der den Task beendet — egal ob
    /// normale Antwort, Text-Wiederholung, leere Antwort oder Werkzeug-Fehlschlag-Häufung.
    /// Speichert immer eine ehrliche Nachricht in Historie und Conversation und schickt sie
    /// an die UI — nie ein stiller Fehler, nie ein endloses Weitermachen.
    ///
    /// `done_text` geht an die UI und in die Model-History; `conversation_text` wird in die
    /// persistente Conversation geschrieben (meist identisch, außer beim Text-Wiederholungsfall,
    /// wo der Original-Text erhalten bleiben muss, damit der Cross-Task-Detektor beim nächsten
    /// Task korrekt vergleichen kann).
    async fn finish_task(&mut self, done_text: String, conversation_text: &str) -> Result<()> {
        self.history.commit_final_text(done_text.clone());

        {
            let mut c = self.conv.lock().unwrap();
            c.push_assistant(conversation_text);
            let _ = c.save();
        }

        // Einmalige USAGE-Meldung am Task-Ende (nicht pro Runde).
        if let Some(usage) = &self.last_usage {
            let _ = self.tx.send(BackendMsg::Usage {
                id: self.task_id.clone(),
                round_tokens: usage.completion_tokens,
            });
        }

        let _ = self.tx.send(BackendMsg::Done {
            id: self.task_id.clone(),
            text: done_text,
        });

        // Verlauf bei Bedarf verdichten (nach dem Senden, blockiert nicht)
        self.maybe_compact().await;
        Ok(())
    }

    async fn run_inner(&mut self) -> Result<()> {
        let tools = tools::tool_definitions();

        // Wiederholungs-Schutz : identische Aktionen in Folge
        // werden erst gebremst, dann abgebrochen. Keine feste Schrittgrenze — Horst
        // läuft, bis er eine echte Antwort hat oder ehrlich aufgibt.
        let mut tracker = action_tracker::ActionTracker::default();
        let mut last_result_ok: bool = true; // erste Iteration: kein vorheriger Fehler

        // Namen der Werkzeuge, deren letzte Aufrufe fehlschlugen (Validierung oder
        // Ausführung) — Häufigkeits-Fenster für `is_repeated_tool_failure`.
        let mut recent_failures: Vec<String> = Vec::new();
        let mut tool_failure_nudges: usize = 0;

        // Aktions-Protokoll für die Conversation: was wurde angefasst, was lief.
        let mut files_touched: Vec<String> = Vec::new();
        let mut commands_run: Vec<String> = Vec::new();

        // Hinweis: Der Verdichtungs-Aufruf (summarize) meldet bewusst keine Usage —
        // kein Task-Bezug, selten.

        // Einmaliger Retry, wenn PENDING_QUESTION_INSTRUCTION nicht half (siehe unten) —
        // verhindert eine Endlosschleife, falls das Modell weiter kein Werkzeug aufruft.
        let mut pending_question_retry_used = false;
        // Einmaliger Retry, wenn der Task bisher noch keine einzige Mutation (Datei
        // geschrieben, Befehl ausgeführt) hatte und die Antwort trotzdem als fertig
        // durchgehen würde (siehe unten). Lesende Werkzeuge (z.B. read_file) zählen
        // bewusst NICHT als Beleg — genau das war die Lücke, die den ersten Anlauf
        // dieses Fixes noch durchrutschen ließ (Modell las die Datei, schrieb aber nie).
        let mut no_tool_retry_used = false;

        loop {
            // Merken, BEVOR chat_with_recovery die Instruktion per `.take()` konsumiert —
            // nur so lässt sich hinterher feststellen, ob diese Runde damit angestoßen wurde.
            let had_pending_question = self.pending_question_instruction.is_some();
            let response = self.chat_with_recovery(&tools).await?;

            // Usage für den Task-Ende senden (nicht pro Runde).
            self.last_usage = response.usage.clone();

            // Dialekt-Auffälligkeit (z.B. Reasoning-ins-falsche-Feld) zusätzlich über IPC
            // sichtbar machen — vorher nur als tracing::warn! im Server-Log.
            if let Some(detail) = &response.dialect_warning {
                let _ = self.tx.send(BackendMsg::DialectWarning {
                    id: self.task_id.clone(),
                    detail: detail.clone(),
                });
            }

            // ── Nur Text → fertig (oder Ankündigungs-Schleife/leere Antwort) ────
            if response.tool_calls.is_empty() {
                let text = response.content.unwrap_or_default();

                // Leere Antwort ohne Werkzeug-Aufruf: nichts wurde getan, aber ohne
                // Gegenmaßnahme würde der Task trotzdem als "fertig" gelten (leere
                // Done-Nachricht, Task bricht kommentarlos ab). Das ist ein echter
                // technischer Fehlschlag (Server lieferte nichts), keine Verhaltens-
                // Vermutung über den Wortlaut — deshalb bleibt nur diese eine Prüfung.
                let is_empty = text.trim().is_empty();

                // War diese Runde durch PENDING_QUESTION_INSTRUCTION angestoßen (Antwort
                // auf eine offene Frage) und trotzdem wieder kein Werkzeug aufgerufen?
                // Rein technische Prüfung (tool_calls leer) — kein Raten am Wortlaut.
                // Genau EIN Retry mit verschärftem Hinweis, danach normal weiter.
                if had_pending_question && !is_empty && !pending_question_retry_used {
                    pending_question_retry_used = true;
                    self.pending_question_instruction =
                        Some(PENDING_QUESTION_RETRY_INSTRUCTION.to_string());
                    // UI-Signal: neue Runde beginnt (klare Trennung zur vorherigen Antwort)
                    let _ = self.tx.send(BackendMsg::RoundStart {
                        id: self.task_id.clone(),
                        reason: "pending_question".to_string(),
                    });
                    continue;
                }

                // Noch keine einzige Mutation in diesem Task (kein Datei-Schreiben, kein
                // Befehl gelaufen), Antwort behauptet aber offenbar eine erledigte Aktion —
                // rein technische Prüfung (files_touched/commands_run leer), kein Raten am
                // Wortlaut. Genau EIN Retry, danach normal weiter.
                let no_mutation_yet = files_touched.is_empty() && commands_run.is_empty();
                if no_mutation_yet && !is_empty && !no_tool_retry_used {
                    no_tool_retry_used = true;
                    self.pending_no_tool_note = Some(NO_TOOL_USED_RETRY_INSTRUCTION.to_string());
                    // UI-Signal: neue Runde beginnt (klare Trennung zur vorherigen Antwort)
                    let _ = self.tx.send(BackendMsg::RoundStart {
                        id: self.task_id.clone(),
                        reason: "no_tool_used".to_string(),
                    });
                    continue;
                }

                // Bei anhaltender Leere: ehrliche Meldung statt eines stillen "fertig".
                // Sonst gilt die Antwort des Modells unverändert als Ergebnis — der Runner
                // führt Werkzeuge aus und meldet echte Fehler zurück, er rät nicht am
                // Wortlaut, ob die KI "wirklich" fertig ist.
                let final_text = if is_empty {
                    EMPTY_STUCK_MESSAGE.to_string()
                } else {
                    text.clone()
                };
                // Das Aktions-Protokoll ergänzen, damit der nächste Task weiß, was getan wurde.
                let conv_text = match action_summary(&files_touched, &commands_run) {
                    Some(a) if text.trim().is_empty() => a,
                    Some(a) => format!("{text}\n\n{a}"),
                    None => text.clone(),
                };
                self.finish_task(final_text, &conv_text).await?;
                return Ok(());
            }

            // ── Tool-Calls abarbeiten: genau EINER pro Runde ─────────────────────
            // Lokale Modelle produzieren in Folge-Calls derselben Runde oft Müll
            // (halbe Argumente, Wiederholungen). Der erste Call läuft; weitere werden
            // mit klarer Ansage zurückgestellt — das Modell wiederholt sie bei Bedarf
            // in der nächsten Runde mit frischem Zwischenstand.
            let mut executed_in_round = false;
            for tool_call in response.tool_calls {
                // LlmToolCall an alle IPC-Clients broadcasten (Live-Monitoring).
                let _ = self.tx.send(BackendMsg::LlmToolCall {
                    id: self.task_id.clone(),
                    tool: tool_call.function.name.clone(),
                    arguments: tool_call.function.arguments.to_string(),
                });
                self.history.commit_tool_call(tool_call.clone());

                if executed_in_round {
                    self.history.commit_tool_result(
                        &tool_call.id,
                        &tool_call.function.name,
                        "Zurückgestellt: Es wird genau ein Werkzeug-Aufruf pro Runde \
                        ausgeführt. Wiederhole diesen Aufruf in deiner nächsten Antwort, \
                        falls er nach dem Ergebnis des ersten noch nötig ist."
                            .to_string(),
                    );
                    continue;
                }

                // Pflichtfelder VOR der Ausführung prüfen — ein ungültiger Aufruf (fehlendes/
                // leeres Pflichtfeld) wird nie ausgeführt.
                let validation = validate::validate_tool_call(
                    &tool_call.function.name,
                    &tool_call.function.arguments,
                );
                let fingerprint = match &validation {
                    Ok(v) => v.fingerprint.clone(),
                    Err(msg) => format!("{}::invalid: {msg}", tool_call.function.name),
                };

                // Wiederholungs-Schutz: exakt dieselbe Aktion wird nach
                // zu vielen Durchläufen NICHT mehr ausgeführt — erst Anstupser, dann
                // ehrliches Aufgeben. Zusätzlich: gleicher Fehler über verschiedene
                // Aktionen hinweg wird erkannt. Jede andere Aktion setzt Fingerprint-
                // Streak zurück, aber Fehler-Muster bleiben bestehen.
                match tracker.register(fingerprint.clone(), last_result_ok) {
                    action_tracker::RepeatCheck::Proceed => {}
                    action_tracker::RepeatCheck::Nudge => {
                        warn!("Wiederholung erkannt — Ausführung blockiert, Modell wird angestupst");
                        self.history.commit_tool_result(
                            &tool_call.id,
                            &tool_call.function.name,
                            "FEHLER: Du wiederholst dieselbe Aktion oder denselben Fehler \
                            mehrfach ohne Fortschritt — dieser Aufruf wurde NICHT ausgeführt. \
                            Wähle einen klar anderen Weg, oder gib eine endgültige Antwort, \
                            wenn du genug weißt oder feststeckst."
                                .to_string(),
                        );
                        continue;
                    }
                    action_tracker::RepeatCheck::GiveUp => {
                        let message = "Ich hänge in einer Wiederholungsschleife fest \
                            (dieselbe Aktion mehrfach ohne Fortschritt) und komme so nicht \
                            weiter. Formulier die Aufgabe gern anders oder gib mir einen \
                            Hinweis, was als Nächstes sinnvoll ist."
                            .to_string();
                        let conv_text = match action_summary(&files_touched, &commands_run) {
                            Some(a) => format!("{message}\n\n{a}"),
                            None => message.clone(),
                        };
                        self.finish_task(message, &conv_text).await?;
                        return Ok(());
                    }
                }

                let result_content = match &validation {
                    Ok(_) => self.execute_tool(&tool_call).await,
                    Err(msg) => msg.clone(),
                };
                executed_in_round = true;
                let ok = !result_content.starts_with("FEHLER:");
                last_result_ok = ok;

                // Aktions-Protokoll: was wurde angefasst, was lief.
                match tool_call.function.name.as_str() {
                    "run_shell" => {
                        if ok {
                            if let Some(c) = tool_call.function.arguments["command"].as_str() {
                                let c = c.trim().to_string();
                                if !c.is_empty() && !commands_run.contains(&c) {
                                    commands_run.push(c);
                                }
                            }
                        }
                    }
                    "write_file" | "edit_file" if ok => {
                        if let Some(p) = tool_call.function.arguments["path"].as_str() {
                            let p = p.trim().to_string();
                            if !p.is_empty() && !files_touched.contains(&p) {
                                files_touched.push(p);
                            }
                        }
                    }
                    _ => {}
                }

                let label = if ok {
                    tool_display_label(&tool_call.function.name, &tool_call.function.arguments)
                } else {
                    None
                };

                let _ = self.tx.send(BackendMsg::ToolResult {
                    id: self.task_id.clone(),
                    ok,
                    tool: tool_call.function.name.clone(),
                    label,
                    output: result_content.clone(),
                });

                self.history.commit_tool_result(
                    &tool_call.id,
                    &tool_call.function.name,
                    result_content,
                );

                if !ok {
                    recent_failures.push(tool_call.function.name.clone());
                    if recent_failures.len() > FAILURE_WINDOW {
                        recent_failures.remove(0);
                    }
                }
            }

            // ── Häufigkeits-basierte Fehlschlag-Erkennung: dasselbe Werkzeug scheitert
            // wiederholt, auch mit Abwechslung dazwischen — begrenzt, endet nie in einer
            // stillen Endlosschleife. ──
            if let Some(failing_tool) = is_repeated_tool_failure(&recent_failures) {
                let failing_tool = failing_tool.to_string();
                if tool_failure_nudges < MAX_TOOL_FAILURE_NUDGES {
                    tool_failure_nudges += 1;
                    warn!("Werkzeug '{failing_tool}' scheitert wiederholt — Hinweis für nächste Anfrage gesetzt");
                    self.pending_tool_failure_note = Some(format!(
                        "Das Werkzeug '{failing_tool}' ist zuletzt mehrfach mit Fehler \
                        zurückgekommen (z.B. fehlende oder leere Pflichtangaben). Prüfe genau, \
                        welche Felder es braucht, bevor du es erneut aufrufst — oder nimm einen \
                        anderen Ansatz."
                    ));
                    recent_failures.clear();
                } else {
                    let message = format!(
                        "Ich komme mit dem Werkzeug '{failing_tool}' nicht weiter — es scheitert \
                        bei mir immer wieder, auch nach mehrfachem Hinweis. Sag mir, wie ich \
                        weitermachen soll, oder versuch es in kleineren Schritten."
                    );
                    // Auch beim Abbruch das Aktions-Protokoll sichern — gerade dann ist
                    // wichtig, was bis dahin schon passiert ist.
                    let conv_text = match action_summary(&files_touched, &commands_run) {
                        Some(a) => format!("{message}\n\n{a}"),
                        None => message.clone(),
                    };
                    self.finish_task(message.clone(), &conv_text).await?;
                    return Ok(());
                }
            }
        }
    }

    /// Ruft das Modell auf und fängt zwei Sonderfälle ab:
    /// 1. Kontext-Überlauf → älteste große Tool-Ergebnisse kürzen und EINMAL neu versuchen.
    /// 2. Komplett leere Modellantwort → für die Fehlersuche festhalten.
    async fn chat_with_recovery(
        &mut self,
        tools: &[crate::api::types::ToolDefinition],
    ) -> Result<crate::api::types::ModelResponse> {
        // Token-Callback: streamt jeden Text-Schnipsel live an die Oberfläche.
        let tx = self.tx.clone();
        let task_id = self.task_id.clone();
        let on_token = move |text: &str| {
            // Leere Tokens überspringen — sie erzeugen im UI nur "leere Luftblasen".
            if text.is_empty() {
                return;
            }
            let _ = tx.send(BackendMsg::Token {
                id: task_id.clone(),
                text: text.to_string(),
            });
        };

        // Der aktuelle Planstand wird bei JEDER Anfrage mitgegeben (nicht in die
        // History committet) — so bleibt er im Blick, egal wie lang der Task wird.
        // Ein evtl. gesetzter Werkzeug-Fehlschlag-Hinweis wird genauso angehängt statt
        // als gefälschte user-Nachricht committet, und danach sofort geleert (einmalig).
        let plan_reminder = self.current_plan.as_ref().map(|p| p.reminder());
        let failure_note = self.pending_tool_failure_note.take();
        // Einmalig — gilt nur für die erste Runde des Tasks, danach geleert.
        let pending_question_note = self.pending_question_instruction.take();
        let no_tool_note = self.pending_no_tool_note.take();
        let mut instruction_parts: Vec<String> = Vec::new();
        if let Some(p) = &self.plan_mode_instruction {
            instruction_parts.push(p.clone());
        }
        if let Some(s) = &self.forced_skill_instruction {
            instruction_parts.push(s.clone());
        }
        if let Some(q) = &pending_question_note {
            instruction_parts.push(q.clone());
        }
        if let Some(n) = &no_tool_note {
            instruction_parts.push(n.clone());
        }
        if let Some(p) = &plan_reminder {
            instruction_parts.push(p.clone());
        }
        if let Some(f) = &failure_note {
            instruction_parts.push(f.clone());
        }
        let combined_instruction = if instruction_parts.is_empty() {
            None
        } else {
            Some(instruction_parts.join("\n\n"))
        };
        let messages = self.history.request_messages(combined_instruction.as_deref());
        let result = self.client.chat_with_tools(messages, tools.to_vec(), None, Some(&on_token)).await;

        let response = match result {
            Ok(r) => r,
            Err(e) => {
                let msg = e.to_string().to_lowercase();
                let is_overflow = msg.contains("context")
                    || msg.contains("too long")
                    || msg.contains("too large")
                    || msg.contains("exceed")
                    || msg.contains("maximum");
                if !is_overflow {
                    return Err(e);
                }
                warn!(
                    "Kontext-Überlauf erkannt (History: {} Nachrichten) — kürze und versuche erneut",
                    self.history.len()
                );
                let freed = self.history.compact_for_overflow(8000);
                if freed == 0 {
                    return Err(e);
                }
                let messages = self.history.request_messages(combined_instruction.as_deref());
                self.client.chat_with_tools(messages, tools.to_vec(), None, Some(&on_token)).await?
            }
        };

        let empty_content = response.content.as_deref().map_or(true, |c| c.trim().is_empty());
        if empty_content && response.tool_calls.is_empty() {
            self.client.dump_invalid_response(&format!(
                "leere Modellantwort: kein Text, keine Tool-Calls, finish_reason={:?}",
                response.finish_reason
            ));

            // Transparenter stiller Neuversuch — kein Fake-Verlaufseintrag, dasselbe
            // Muster wie beim Kontext-Überlauf oben: einmal identisch neu anfragen.
            warn!("Leere Modellantwort — versuche einmal transparent erneut");
            let retry_messages = self.history.request_messages(combined_instruction.as_deref());
            if let Ok(retry_response) = self
                .client
                .chat_with_tools(retry_messages, tools.to_vec(), None, Some(&on_token))
                .await
            {
                return Ok(retry_response);
            }
        }

        Ok(response)
    }

    /// Verteilt einen Werkzeug-Aufruf an die passende Handler-Methode (in den Untermodulen).
    async fn execute_tool(&mut self, tool_call: &ToolCall) -> String {
        let name = &tool_call.function.name;
        let args = &tool_call.function.arguments;

        match name.as_str() {
            "run_shell" => self.execute_shell(args).await,
            "read_file" => self.execute_read_file(args),
            "write_file" => self.execute_write_file(args),
            "list_dir" => self.execute_list_dir(args),
            "notify" => self.execute_notify(args).await,
            "web_search" => self.execute_web_search(args).await,
            "read_url" => self.execute_read_url(args).await,
            "click_link" => self.execute_click_link(args).await,
            "download_image" => self.execute_download_image(args).await,
            "search_files" => self.execute_search_files(args),
            "search_in_files" => self.execute_search_in_files(args),
            "edit_file" => self.execute_edit_file(args),
            "view_image" => self.execute_view_image(args).await,
            "list_background" => self.execute_list_background(),
            "stop_background" => self.execute_stop_background(args),
            "dbus_call" => self.execute_dbus_call(args).await,
            "dbus_introspect" => self.execute_dbus_introspect(args),
            "setze_plan" => self.execute_setze_plan(args),
            "merke_dir" => self.execute_merke_dir(args).await,
            "erinnere_dich" => self.execute_erinnere_dich(args),
            "lies_anleitung" => self.execute_lies_anleitung(args),
            "lies_fenster" => self.execute_lies_fenster(args),
            "klicke_element" => self.execute_klicke_element(args),
            "schreibe_in_feld" => self.execute_schreibe_in_feld(args),
            "frage_nutzer" => self.execute_frage_nutzer(args).await,
            other => format!("FEHLER: Unbekanntes Tool '{other}'"),
        }
    }

    /// Holt die Genehmigung des Nutzers für eine verändernde Aktion. Genutzt von den
    /// Tool-Handlern (z.B. shell_tools) bei wichtigen Befehlen.
    async fn request_approval(&self, command: String, reason: String) -> Result<bool, String> {
        let (approval_tx, approval_rx) = oneshot::channel::<bool>();
        {
            let mut map = self.approvals.lock().unwrap();
            map.insert(self.task_id.clone(), approval_tx);
        }

        let sent = self.tx.send(BackendMsg::ToolRequest {
            id: self.task_id.clone(),
            command,
            reason,
        });

        if sent.is_err() {
            return Err("FEHLER: Verbindung zu Electron unterbrochen".to_string());
        }

        match tokio::time::timeout(std::time::Duration::from_secs(300), approval_rx).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(_)) => {
                warn!("Approval-Channel geschlossen");
                Err("FEHLER: Genehmigung abgebrochen".to_string())
            }
            Err(_) => Err("FEHLER: Genehmigung abgelaufen (Timeout)".to_string()),
        }
    }
}
