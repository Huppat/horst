/// Horst Agent Runner — führt einen einzelnen Chat-Task durch.
///
/// Dieses Modul enthält die Orchestrierung (Lebenszyklus, Chat-Schleife, Verdichtung,
/// Schleifen-Erkennung, Tool-Dispatch). Die einzelnen Werkzeuge liegen in eigenen
/// Untermodulen (web_tools, fs_tools, memory_tools, system_tools, vision_tools,
/// shell_tools) als weitere `impl Runner`-Blöcke.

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

/// Kurze Kennung (Pfad/URL) für Werkzeuge, deren Ausgabe im Chat lang werden kann.
/// `None` heißt: normale, unmittelbare Anzeige in der UI (kein Einklappen).
fn tool_display_label(name: &str, args: &serde_json::Value) -> Option<String> {
    let field = match name {
        "read_file" | "list_dir" | "search_files" | "search_in_files" => "path",
        "read_url" => "url",
        _ => return None,
    };
    args[field].as_str().map(|s| s.to_string())
}

/// Erkennt, ob sich Horst in einer Schleife wiederholt. Geprüft werden Zyklen der
/// Länge 1–3 am Ende der Aufruf-Folge:
///   Länge 1 (immer dasselbe):   5 Wiederholungen
///   Länge 2 (Doppelschleife):   3 Durchläufe
///   Länge 3:                    3 Durchläufe
fn is_repeating_loop(recent: &[String]) -> bool {
    for (cycle_len, min_reps) in [(1usize, 5usize), (2, 3), (3, 3)] {
        let needed = cycle_len * min_reps;
        if recent.len() < needed {
            continue;
        }
        let tail = &recent[recent.len() - needed..];
        let pattern = &tail[..cycle_len];
        if tail.chunks(cycle_len).all(|chunk| chunk == pattern) {
            return true;
        }
    }
    false
}

/// Erkennt, ob ein Werkzeug innerhalb der letzten Aufrufe wiederholt gescheitert ist —
/// unabhängig von exakter Aufeinanderfolge (im Gegensatz zu `is_repeating_loop`). Das ist der
/// eigentliche Fix für den Kontextüberlauf vom 2026-07-01: `run_shell` scheiterte immer
/// wieder mit leeren Argumenten, aber zwischendurch lagen echte, unterschiedliche Aufrufe —
/// ein rein konsekutiver Zähler (wie `is_repeating_loop` oder das alte Sancho2-Projekt es
/// machen) setzt sich dabei jedes Mal zurück und greift nie. Gibt den Namen des betroffenen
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

/// Wie oft das Modell pro Task bei einer Ankündigungs-Schleife angestupst wird.
const MAX_REPEAT_NUDGES: usize = 1;

/// Laufzeit-Anstups (KEIN System-Prompt): zwingt das Modell vom Ankündigen zur Tat.
/// Allgemein gehalten (nicht mehr nur write_file-spezifisch), weil dieser Anstups auch bei
/// Ankündigungen ohne jeden Werkzeug-Aufruf greift, egal welches Werkzeug eigentlich gebraucht
/// würde (z.B. "ich kompiliere jetzt" ohne run_shell-Aufruf).
const REPEAT_NUDGE: &str = "Du hast die Aktion nur angekündigt, aber kein Werkzeug \
    aufgerufen. Führe sie JETZT wirklich aus, mit dem passenden Werkzeug (z.B. run_shell zum \
    Ausführen/Kompilieren/Testen, write_file/edit_file zum Schreiben). Bei sehr großem Inhalt \
    erst das Grundgerüst, dann mit write_file (append=true) Stück für Stück ergänzen. Nur \
    Ankündigen zählt nicht.";

/// Ehrliche Meldung, wenn das Modell sich trotz Anstups weiter im Kreis dreht.
const STUCK_MESSAGE: &str = "Ich drehe mich hier im Kreis und bekomme die Aufgabe so nicht \
    in einem Stück hin. Sag mir, wie ich weitermachen soll — zum Beispiel in kleineren \
    Schritten, als mehrere Dateien, oder mit einer einfacheren Variante.";

/// Laufzeit-Anstups bei leerer Modellantwort (kein Text, kein Werkzeug-Aufruf).
const EMPTY_NUDGE: &str = "Deine letzte Antwort kam leer zurück — ohne Text und ohne \
    Werkzeug-Aufruf. Mach mit der Aufgabe direkt weiter: rufe das nötige Werkzeug auf \
    oder schreib eine echte Antwort.";

/// Laufzeit-Anstups, wenn Code geschrieben, aber nie ausgeführt/kompiliert wurde.
/// Wird höchstens einmal pro Task ausgelöst — danach gilt die Antwort des Modells.
const VERIFY_NUDGE: &str = "Du hast Code geschrieben, aber nichts davon ausgeführt oder \
    kompiliert. Prüfe dein Ergebnis JETZT mit run_shell (Programm starten, kompilieren \
    oder einen kurzen Testlauf machen) und behebe auftretende Fehler, bevor du fertig \
    meldest.";

/// Ehrliche Meldung, wenn die Antwort trotz Anstups weiter leer bleibt.
const EMPTY_STUCK_MESSAGE: &str = "Meine letzte Antwort kam leer zurück und ich komme so \
    nicht weiter. Versuch es bitte nochmal oder sag mir, wie ich weitermachen soll.";

/// Obergrenzen für die Aktions-Zusammenfassung am Task-Ende.
const ACTION_SUMMARY_MAX_ITEMS: usize = 6;
const ACTION_COMMAND_MAX_CHARS: usize = 100;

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
        parts.push(format!("Dateien geschrieben/geändert: {}", list(files, 120)));
    }
    if !commands.is_empty() {
        parts.push(format!("Befehle ausgeführt: {}", list(commands, ACTION_COMMAND_MAX_CHARS)));
    }
    Some(format!("[Aktionen dieses Tasks — {}]", parts.join("; ")))
}

/// Erkennt Antworten, die Ausführung nur NACHSPIELEN: Befehlsblöcke im Text oder ein
/// imitiertes Aktions-Protokoll, obwohl im Task kein einziges Werkzeug lief. Live
/// beobachtet (2026-07-02): das Modell schrieb dbus-Befehle als ```bash```-Block und
/// erfand sogar "[Aktionen dieses Tasks — …]"-Zeilen, statt run_shell aufzurufen.
fn fakes_execution_in_text(text: &str) -> bool {
    text.contains("```bash")
        || text.contains("```sh")
        || text.contains("[Aktionen dieses Tasks")
}

/// Normalisiert Text für den Wiederholungs-Vergleich: klein, Whitespace zusammengefasst.
fn normalize_for_compare(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Erkennt, ob zwei Text-Antworten praktisch dieselbe sind. Trifft die typische
/// Ankündigungs-Schleife (das Modell wiederholt fast wortgleich denselben Plan).
/// Gleichheit nach Normalisierung ODER langer gemeinsamer Präfix (> 90 %) zählt als
/// Wiederholung. Sehr kurze Texte werden ignoriert (zu fehleranfällig).
fn is_near_repeat(a: &str, b: &str) -> bool {
    let a = normalize_for_compare(a);
    let b = normalize_for_compare(b);
    if a.len() < 40 || b.len() < 40 {
        return false;
    }
    if a == b {
        return true;
    }
    let common = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .count();
    let longer = a.chars().count().max(b.chars().count());
    longer > 0 && (common as f64 / longer as f64) > 0.9
}

pub struct Runner {
    task_id: String,
    client: LlmClient,
    history: ModelHistory,
    workspace: std::path::PathBuf,
    config: AppConfig,
    tx: tokio::sync::mpsc::Sender<BackendMsg>,
    approvals: ApprovalMap,
    conv: ConversationLog,
    memory: MemoryStore,
    passwords: PasswordMap,
    sudo_password: SudoPassword,
    questions: QuestionMap,
    /// Aktueller Arbeitsplan (per setze_plan gesetzt), task-gebunden.
    current_plan: Option<plan::TaskPlan>,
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
        tx: tokio::sync::mpsc::Sender<BackendMsg>,
        approvals: ApprovalMap,
        conv: ConversationLog,
        memory: MemoryStore,
        passwords: PasswordMap,
        sudo_password: SudoPassword,
        questions: QuestionMap,
    ) -> Result<Self> {
        let api_url = format!("{}{}", config.api_base, config.api_path);
        let client = LlmClient::new(
            api_url,
            config.api_key.clone(),
            config.model.clone(),
            config.temperature,
            0.95,
            40,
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
        })
    }

    /// Faltet die ältesten Turns per KI in die rollierende Zusammenfassung, wenn der
    /// Verlauf zu lang geworden ist. Bei einem KI-Fehler bleibt alles unverändert.
    async fn maybe_compact(&self) {
        let (old_turns, existing) = {
            let c = self.conv.lock().unwrap();
            if !c.needs_compaction() {
                return;
            }
            // Dieselbe älteste Hälfte, die take_oldest_for_compaction gleich entfernt.
            let n = (c.turns.len() / 2).max(1);
            (c.turns[..n].to_vec(), c.summary.clone())
        };

        let Some(new_summary) = self.summarize(&existing, &old_turns).await else {
            return;
        };

        let mut c = self.conv.lock().unwrap();
        c.take_oldest_for_compaction();
        c.set_summary(new_summary);
        let _ = c.save();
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
            Fasse den gesamten bisherigen Verlauf in wenigen knappen deutschen Sätzen zusammen. \
            Gib nur die Zusammenfassung aus, ohne Einleitung."
        );
        let messages = vec![
            WireMessage::text("system", "Du fasst Gesprächsverläufe knapp und sachlich zusammen."),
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
        if self.tx.send(BackendMsg::PasswordRequest { id: self.task_id.clone() }).await.is_err() {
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
    pub(super) async fn ask_user(&self, question: &str) -> Option<String> {
        let (tx, rx) = oneshot::channel::<String>();
        {
            let mut map = self.questions.lock().unwrap();
            map.insert(self.task_id.clone(), tx);
        }
        if self.tx.send(BackendMsg::QuestionRequest {
            id: self.task_id.clone(),
            question: question.to_string(),
        }).await.is_err() {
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
            }).await;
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

        let _ = self.tx.send(BackendMsg::Done {
            id: self.task_id.clone(),
            text: done_text,
        }).await;

        // Verlauf bei Bedarf verdichten (nach dem Senden, blockiert nicht)
        self.maybe_compact().await;
        Ok(())
    }

    async fn run_inner(&mut self) -> Result<()> {
        let tools = tools::tool_definitions();

        // Fingerabdrücke der letzten Werkzeug-Aufrufe für die Schleifen-Erkennung.
        // Keine feste Schrittgrenze — Horst läuft, bis er eine echte Antwort hat.
        let mut recent_calls: Vec<String> = Vec::new();

        // Namen der Werkzeuge, deren letzte Aufrufe fehlschlugen (Validierung oder
        // Ausführung) — Häufigkeits-Fenster für `is_repeated_tool_failure`.
        let mut recent_failures: Vec<String> = Vec::new();
        let mut tool_failure_nudges: usize = 0;

        // Ankündigungs-Schleife über Task-Grenzen erkennen: die vorige Antwort als
        // Vergleichsbasis, plus ein begrenzter Anstups-Zähler (max. einmal pro Task).
        let mut last_final: Option<String> = self.conv.lock().unwrap().last_assistant_text();
        let mut nudge_count: usize = 0;

        // Verifikations-Nudge: Wurde in diesem Task Code geschrieben, aber nie etwas
        // per run_shell ausgeführt, wird das Modell einmal zum Prüfen angestupst.
        let mut code_written = false;
        let mut shell_ran = false;
        let mut verify_nudged = false;

        // Aktions-Protokoll für die Conversation: was wurde angefasst, was lief.
        let mut files_touched: Vec<String> = Vec::new();
        let mut commands_run: Vec<String> = Vec::new();

        // Hinweis: Der Verdichtungs-Aufruf (summarize) meldet bewusst keine Usage —
        // kein Task-Bezug, selten.

        loop {
            let response = self.chat_with_recovery(&tools).await?;

            // Echte Token-Zählung der soeben beendeten Runde an die UI melden.
            if let Some(usage) = &response.usage {
                let _ = self.tx.send(BackendMsg::Usage {
                    id: self.task_id.clone(),
                    round_tokens: usage.completion_tokens,
                }).await;
            }

            // ── Nur Text → fertig (oder Ankündigungs-Schleife/leere Antwort) ────
            if response.tool_calls.is_empty() {
                let text = response.content.unwrap_or_default();

                // Leere Antwort ohne Werkzeug-Aufruf: nichts wurde getan, aber ohne
                // Gegenmaßnahme würde der Task trotzdem als "fertig" gelten (leere
                // Done-Nachricht, Task bricht kommentarlos ab).
                let is_empty = text.trim().is_empty();

                // Gleicht die neue Antwort fast wortgleich der vorigen, hat das Modell
                // nur angekündigt statt zu handeln.
                let repeats = !is_empty
                    && last_final.as_deref().map_or(false, |prev| is_near_repeat(prev, &text));

                // Text endet mit Doppelpunkt ("... füge ich jetzt ein:") und bricht dort ab,
                // OHNE einen Werkzeug-Aufruf zu machen — live beobachtetes Muster: das Modell
                // kündigt die Aktion an und hört dann auf, schon beim allerersten Versuch
                // (kein Wiederholungsfall, daher greift `repeats` hier nicht).
                let cut_off_before_action = !is_empty && text.trim_end().ends_with(':');

                // Ausführung nur nachgespielt: Befehle im Text, aber kein einziger
                // Werkzeug-Aufruf im ganzen Task.
                let fakes_execution =
                    !is_empty && recent_calls.is_empty() && fakes_execution_in_text(&text);

                // Einmal hart anstupsen und im selben Task einen echten Versuch erzwingen.
                if (repeats || is_empty || cut_off_before_action || fakes_execution)
                    && nudge_count < MAX_REPEAT_NUDGES {
                    nudge_count += 1;
                    if is_empty {
                        warn!("Leere Modellantwort ohne Werkzeug-Aufruf — Modell wird angestupst");
                        self.history.commit_user_message(EMPTY_NUDGE.to_string());
                    } else {
                        warn!("Ankündigungs-Schleife oder Abbruch vor der Aktion erkannt — Modell wird zum Werkzeug-Aufruf gestupst");
                        last_final = Some(text);
                        self.history.commit_user_message(REPEAT_NUDGE.to_string());
                    }
                    continue;
                }

                // Code geschrieben, aber nie ausgeführt/kompiliert? Einmal zum
                // Verifizieren anstupsen — danach zählt die Antwort des Modells
                // (kein endloses Nachbohren, der Nutzer kann selbst nachfassen).
                if !is_empty && !repeats && code_written && !shell_ran && !verify_nudged {
                    verify_nudged = true;
                    warn!("Code geschrieben, aber nie ausgeführt — Modell wird zur Verifikation gestupst");
                    last_final = Some(text);
                    self.history.commit_user_message(VERIFY_NUDGE.to_string());
                    continue;
                }

                // Bei anhaltender Wiederholung/Leere: ehrliche Meldung statt eines
                // stillen "fertig". Sonst die normale Antwort.
                let final_text = if is_empty {
                    EMPTY_STUCK_MESSAGE.to_string()
                } else if repeats || cut_off_before_action {
                    STUCK_MESSAGE.to_string()
                } else {
                    text.clone()
                };
                // Immer den Originaltext in die Conversation (nie STUCK_MESSAGE), damit der
                // Cross-Task-Detektor beim nächsten Task korrekt vergleichen kann — plus
                // das Aktions-Protokoll, damit der nächste Task weiß, was getan wurde.
                let conv_text = match action_summary(&files_touched, &commands_run) {
                    Some(a) if text.trim().is_empty() => a,
                    Some(a) => format!("{text}\n\n{a}"),
                    None => text.clone(),
                };
                self.finish_task(final_text, &conv_text).await?;
                return Ok(());
            }

            // ── Tool-Calls abarbeiten ─────────────────────────────────────
            for tool_call in response.tool_calls {
                self.history.commit_tool_call(tool_call.clone());

                // Pflichtfelder VOR der Ausführung prüfen — ein ungültiger Aufruf (fehlendes/
                // leeres Pflichtfeld) wird nie ausgeführt.
                let validation = validate::validate_tool_call(
                    &tool_call.function.name,
                    &tool_call.function.arguments,
                );
                let result_content = match &validation {
                    Ok(_) => self.execute_tool(&tool_call).await,
                    Err(msg) => msg.clone(),
                };
                let ok = !result_content.starts_with("FEHLER:");

                // Buchführung für Verifikations-Nudge und Aktions-Protokoll.
                match tool_call.function.name.as_str() {
                    "run_shell" => {
                        shell_ran = true;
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
                            if syntax_check::is_runnable_code_file(p) {
                                code_written = true;
                            }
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
                }).await;

                self.history.commit_tool_result(
                    &tool_call.id,
                    &tool_call.function.name,
                    result_content,
                );

                let fingerprint = match &validation {
                    Ok(v) => v.fingerprint.clone(),
                    Err(_) => format!("{}::invalid", tool_call.function.name),
                };
                recent_calls.push(fingerprint);
                if recent_calls.len() > 16 {
                    recent_calls.remove(0);
                }

                if !ok {
                    recent_failures.push(tool_call.function.name.clone());
                    if recent_failures.len() > FAILURE_WINDOW {
                        recent_failures.remove(0);
                    }
                }
            }

            // ── Schleifen-Erkennung: exakt wiederholte Aufruf-Ketten ──
            if is_repeating_loop(&recent_calls) {
                warn!("Wiederholungs-Schleife erkannt — Modell wird angestupst");
                self.history.commit_user_message(
                    "Du wiederholst denselben Ablauf immer wieder. Überdenke deinen Ansatz — \
                    versuche einen anderen Weg oder antworte direkt, falls du genug Informationen hast."
                        .to_string(),
                );
                recent_calls.clear();
            }

            // ── Häufigkeits-basierte Fehlschlag-Erkennung: dasselbe Werkzeug scheitert
            // wiederholt, auch mit Abwechslung dazwischen — begrenzt, endet nie in einer
            // stillen Endlosschleife. ──
            if let Some(failing_tool) = is_repeated_tool_failure(&recent_failures) {
                let failing_tool = failing_tool.to_string();
                if tool_failure_nudges < MAX_TOOL_FAILURE_NUDGES {
                    tool_failure_nudges += 1;
                    warn!("Werkzeug '{failing_tool}' scheitert wiederholt — Modell wird angestupst");
                    self.history.commit_user_message(format!(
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
            let _ = tx.try_send(BackendMsg::Token {
                id: task_id.clone(),
                text: text.to_string(),
            });
        };

        // Der aktuelle Planstand wird bei JEDER Anfrage mitgegeben (nicht in die
        // History committet) — so bleibt er im Blick, egal wie lang der Task wird.
        let plan_reminder = self.current_plan.as_ref().map(|p| p.reminder());
        let messages = self.history.request_messages(plan_reminder.as_deref());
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
                let messages = self.history.request_messages(plan_reminder.as_deref());
                self.client.chat_with_tools(messages, tools.to_vec(), None, Some(&on_token)).await?
            }
        };

        let empty_content = response.content.as_deref().map_or(true, |c| c.trim().is_empty());
        if empty_content && response.tool_calls.is_empty() {
            self.client.dump_invalid_response(&format!(
                "leere Modellantwort: kein Text, keine Tool-Calls, finish_reason={:?}",
                response.finish_reason
            ));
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
        }).await;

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

#[cfg(test)]
mod tests {
    use super::{action_summary, is_near_repeat, is_repeated_tool_failure, is_repeating_loop};

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn action_summary_none_without_actions() {
        assert_eq!(action_summary(&[], &[]), None);
    }

    #[test]
    fn detects_faked_execution_in_text() {
        use super::fakes_execution_in_text;
        assert!(fakes_execution_in_text("Ich führe aus:\n```bash\ndbus-send --dest=x\n```"));
        assert!(fakes_execution_in_text("Fertig. [Aktionen dieses Tasks — Befehle ausgeführt: ls]"));
        assert!(!fakes_execution_in_text("Dein Drucker heißt HP LaserJet."));
        assert!(!fakes_execution_in_text("Hier der Code:\n```python\nprint(1)\n```"));
    }

    #[test]
    fn action_summary_lists_files_and_commands() {
        let s = action_summary(
            &strings(&["spiel.py", "assets/level1.json"]),
            &strings(&["python3 spiel.py"]),
        )
        .unwrap();
        assert!(s.contains("spiel.py"));
        assert!(s.contains("assets/level1.json"));
        assert!(s.contains("python3 spiel.py"));
        assert!(s.starts_with("[Aktionen dieses Tasks"));
    }

    #[test]
    fn action_summary_caps_long_lists() {
        let files: Vec<String> = (0..10).map(|i| format!("datei{i}.py")).collect();
        let s = action_summary(&files, &[]).unwrap();
        assert!(s.contains("(+4 weitere)"));
        assert!(!s.contains("datei9.py"), "über der Obergrenze wird nicht mehr aufgezählt");
    }

    #[test]
    fn action_summary_truncates_long_commands() {
        let long_cmd = format!("bash -c '{}'", "x".repeat(300));
        let s = action_summary(&[], &[long_cmd]).unwrap();
        assert!(s.contains('…'));
        assert!(s.chars().count() < 250);
    }

    #[test]
    fn near_repeat_detects_identical_announcement() {
        let a = "Ich erstelle das Browser-OS. Das wird eine einzelne HTML-Datei mit allem drin. Plan: 1. Desktop";
        assert!(is_near_repeat(a, a));
    }

    #[test]
    fn near_repeat_detects_almost_identical() {
        let a = "Ich erstelle das Browser-OS. Das wird eine einzelne HTML-Datei mit allem drin. Plan: 1. Desktop, 2. Apps";
        let b = "Ich erstelle das Browser-OS. Das wird eine einzelne HTML-Datei mit allem drin. Plan: 1. Desktop, 2. Apps!";
        assert!(is_near_repeat(a, b));
    }

    #[test]
    fn near_repeat_ignores_short_texts() {
        assert!(!is_near_repeat("ja", "ja"));
    }

    #[test]
    fn near_repeat_rejects_different_texts() {
        let a = "Die Datei wurde erstellt und enthält jetzt den fertigen Quellcode für die Stadt.";
        let b = "Ich habe das Problem mit den Autos behoben, sie fahren nun korrekt auf den Straßen.";
        assert!(!is_near_repeat(a, b));
    }

    fn seq(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn detects_five_identical_in_a_row() {
        assert!(is_repeating_loop(&seq(&["A", "A", "A", "A", "A"])));
    }

    #[test]
    fn four_identical_is_not_yet_a_loop() {
        assert!(!is_repeating_loop(&seq(&["A", "A", "A", "A"])));
    }

    #[test]
    fn detects_alternating_double_loop() {
        assert!(is_repeating_loop(&seq(&["A", "B", "A", "B", "A", "B"])));
    }

    #[test]
    fn two_alternations_are_not_yet_a_loop() {
        assert!(!is_repeating_loop(&seq(&["A", "B", "A", "B"])));
    }

    #[test]
    fn detects_triple_cycle() {
        assert!(is_repeating_loop(&seq(&["A", "B", "C", "A", "B", "C", "A", "B", "C"])));
    }

    #[test]
    fn varied_work_is_not_a_loop() {
        assert!(!is_repeating_loop(&seq(&["A", "B", "C", "D", "E", "A", "F"])));
    }

    #[test]
    fn loop_detected_only_at_the_end() {
        assert!(!is_repeating_loop(&seq(&["A", "A", "A", "A", "A", "B", "C"])));
    }

    /// Regressionstest für den echten Vorfall vom 2026-07-01: `run_shell` scheiterte
    /// wiederholt mit leeren Argumenten, aber zwischendurch liefen echte, unterschiedliche
    /// Aufrufe — die exakte Konsekutiv-Erkennung (auch im alten Sancho2-Projekt so gebaut)
    /// wird davon getäuscht und feuert nie. Der neue Häufigkeits-Detektor lässt sich davon
    /// nicht täuschen, weil nur fehlgeschlagene Aufrufe überhaupt ins Fenster kommen.
    #[test]
    fn alternating_failures_dodge_exact_repeat_detector_but_not_frequency_detector() {
        // Exakte Aufruf-Fingerabdrücke wie im echten Log: leere Aufrufe sind identisch,
        // die "gültigen" Aufrufe dazwischen sind jeweils unterschiedlich.
        let exact_calls = seq(&[
            "run_shell::empty", "run_shell::empty", "run_shell::empty", "run_shell::empty",
            "run_shell::cmdK", "run_shell::empty", "run_shell::cmdL", "run_shell::empty",
        ]);
        assert!(
            !is_repeating_loop(&exact_calls),
            "der alte, rein konsekutive Detektor müsste hier eigentlich (fälschlich) still bleiben"
        );

        // Nur die fehlgeschlagenen Versuche laufen ins Häufigkeits-Fenster ein (Erfolge
        // werden gar nicht erst hinzugefügt) — genau deshalb täuscht die Abwechslung nicht.
        let failures = seq(&["run_shell", "run_shell", "run_shell", "run_shell"]);
        assert_eq!(is_repeated_tool_failure(&failures), Some("run_shell"));
    }

    #[test]
    fn three_failures_are_not_yet_a_pattern() {
        let failures = seq(&["run_shell", "run_shell", "run_shell"]);
        assert_eq!(is_repeated_tool_failure(&failures), None);
    }

    #[test]
    fn failures_of_different_tools_do_not_combine() {
        let failures = seq(&["run_shell", "write_file", "run_shell", "write_file", "run_shell"]);
        assert_eq!(is_repeated_tool_failure(&failures), None);
    }

    #[test]
    fn old_failures_outside_the_window_do_not_count() {
        // 4 alte Fehlschläge fallen aus dem Fenster (Größe 10) heraus, wenn genug andere
        // (unterschiedliche) Einträge danach folgen — keiner davon erreicht selbst die Schwelle.
        let mut failures = seq(&["run_shell", "run_shell", "run_shell", "run_shell"]);
        failures.extend(seq(&["a", "b", "c", "d", "e", "f", "g"]));
        assert_eq!(is_repeated_tool_failure(&failures), None);
    }
}
