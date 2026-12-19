/// Horst Agent Runner — führt einen einzelnen Chat-Task durch.
///
/// Dieses Modul enthält die Orchestrierung (Lebenszyklus, Chat-Schleife, Verdichtung,
/// Schleifen-Erkennung, Tool-Dispatch). Die einzelnen Werkzeuge liegen in eigenen
/// Untermodulen (web_tools, fs_tools, memory_tools, system_tools, vision_tools,
/// shell_tools) als weitere `impl Runner`-Blöcke.

mod action_tracker;
mod flux_warten;
mod fs_tools;
mod gui_tools;
mod interaction_tools;
mod memory_tools;
mod plan;
mod shell_tools;
mod syntax_check;
mod system_tools;
mod terminal_tool;
mod validate;
mod vision_tools;
mod web_tools;

use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use tracing::warn;

use crate::agent::fact_store::{Fact, FactStore};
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
/// Mitten in einem laufenden Task eingesprochene Sätze (task_id → Texte in der
/// Reihenfolge des Einsprechens). Anders als die Karten darüber wird hier niemand
/// blockiert: der Runner holt die Texte an der Runden-Grenze ab, weil ein schon
/// laufender Schritt bewusst zu Ende laufen darf — die Einsprache korrigiert den
/// weiteren Weg, sie wirft den laufenden nicht weg.
pub type EinspruchMap = Arc<Mutex<HashMap<String, Vec<String>>>>;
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

/// Ehrliche Meldung, wenn die Antwort trotz der Neuversuche auf anderer Denk-Stufe
/// weiter leer bleibt.
const EMPTY_STUCK_MESSAGE: &str = "Meine letzte Antwort kam leer zurück und ich komme so \
    nicht weiter. Versuch es bitte nochmal oder sag mir, wie ich weitermachen soll.";

/// Die zwei Denk-Stufen, die ein Neuversuch nach einer leeren Antwort als Nächstes
/// probiert — die aktuelle ausgelassen. Reihenfolge nach gemessener Zuverlässigkeit
/// (15.12.2026, je 15 Würfe mit derselben Anfrage an dieselbe Engine: `medium` 0 leere
/// Antworten, `high` 1, `off` 0, die identische Anfrage wiederholen 8). `off` zuletzt,
/// weil es die Leere zwar beseitigt, dem Modell aber das Denken ganz nimmt und die
/// Antworten messbar kürzer werden.
///
/// Wirksam wird die Leiter nur, weil eine andere Stufe auch das Chat-Template ändert:
/// die Engine trifft damit einen anderen Prompt-Cache-Eintrag, und genau das wiederholt
/// der identische Wurf eben nicht.
fn eskalations_stufen(aktuelle: &str) -> [&'static str; 2] {
    const REIHENFOLGE: [&str; 3] = ["medium", "high", "off"];
    let mut stufen = ["medium", "high"];
    let mut genommen = 0usize;
    for stufe in REIHENFOLGE {
        if stufe != aktuelle && genommen < 2 {
            stufen[genommen] = stufe;
            genommen += 1;
        }
    }
    stufen
}

/// Meldung für einen vom Nutzer manuell abgebrochenen Task. `pub(crate)`, weil ipc.rs
/// sie sofort an die UI schickt und der Runner denselben Wortlaut in Verlauf und
/// Model-History schreibt — zwei verschiedene Texte an zwei Stellen wären hier ein
/// Programmierfehler, kein Gestaltungsunterschied.
pub(crate) const CANCELLED_MESSAGE: &str = "Abgebrochen.";

/// Anweisung, die bei aktiviertem Plan-Modus für den ganzen Task an die System-
/// Nachricht angehängt wird (temporary_instruction, wie plan_reminder).
const PLAN_MODE_INSTRUCTION: &str = "Plan-Modus: ZUERST einzeln Klärungsfragen \
    über frage_nutzer (Ziel, Einschränkungen, Erfolgskriterium). Dann Ansatz \
    vorschlagen und bestätigen lassen. ERST DANACH setze_plan und Umsetzung.";

/// Einmaliger Hinweis für die erste Runde eines Tasks, wenn die letzte Antwort des
/// vorigen Tasks mit einem Fragezeichen endete — der Nutzer antwortet darauf oft nur
/// kurz ("ja"), und ohne diesen Anstoß behauptet das Modell gern einen Erfolg, statt
/// die zuvor vorgeschlagene Aktion tatsächlich per Werkzeug auszuführen.
const PENDING_QUESTION_INSTRUCTION: &str =
    "Vorige Antwort endete mit einer Frage. Falls Zustimmung: Werkzeug SOFORT aufrufen, \
    nicht nur behaupten.";

/// Obergrenze für die eskalierenden Nudge-Versuche unten (pending_question ODER
/// no_tool_used — beide teilen sich denselben Zähler und dieselbe Eskalationsreihe).
const MAX_NO_ACTION_RETRIES: usize = 5;

/// Eskalierende Nudge-Reihe, wenn trotz Aufforderung immer wieder kein Werkzeug
/// aufgerufen wurde (bzw. keine echte Änderung bewirkt hat). Statt denselben Hinweis
/// bis zu 5x zu wiederholen (bringt nichts, wenn das Modell ihn beim ersten Mal schon
/// ignoriert hat), probiert jede Runde einen ANDEREN Ansatz — rein prozedurale
/// Anweisungen ("tu X"), kein Raten am Wortlaut der bisherigen Antworten.
const NO_ACTION_RETRY_INSTRUCTIONS: [&str; MAX_NO_ACTION_RETRIES] = [
    "Kein Werkzeug benutzt. Jetzt aufrufen.",
    "Nicht erklären. Werkzeug aufrufen.",
    "Anderer Weg: sofort ein Werkzeug nutzen.",
    "Erst read_file oder list_dir, dann write_file/edit_file. Jetzt.",
    "Nur Werkzeug-Aufruf. Kein Text.",
];

/// Eigene Eskalationsreihe für den Fall, dass write_file/edit_file zwar LIEF, aber
/// der Dateiinhalt gegenüber dem Stand vor diesem Task unverändert blieb (Vergleich
/// über pre_edit_snapshots) — ein anderer Fehler als "gar kein Werkzeug benutzt" und
/// braucht deshalb einen anderen Rat: nicht "ruf ein Werkzeug auf" (das wurde ja
/// schon getan), sondern "die Änderung selbst war wirkungslos, prüfe warum". Live
/// beobachtet 2026-07-12: edit_file mit identischem old/new-Text lief "erfolgreich",
/// hat aber nichts bewirkt — die generische Reihe oben passte inhaltlich nicht.
const NO_OP_EDIT_RETRY_INSTRUCTIONS: [&str; MAX_NO_ACTION_RETRIES] = [
    "Deine letzte Änderung hatte keine Wirkung — alter und neuer Text waren identisch. \
    Datei mit read_file neu lesen und die tatsächliche Stelle finden.",
    "Immer noch keine echte Änderung. Zitiere beim nächsten edit_file exakt die \
    Zeile(n) aus der aktuellen Datei, die du ersetzen willst — nicht aus der Erinnerung.",
    "Anderer Ansatz: den ganzen betroffenen Abschnitt neu schreiben statt eine \
    einzelne Zeile zu ersetzen.",
    "Prüfe mit read_file, ob der Pfad überhaupt die richtige Datei ist, bevor du \
    erneut editierst.",
    "Nur ein Werkzeug-Aufruf mit garantiert unterschiedlichem alten und neuen Text. \
    Kein Text davor.",
];

/// Wird gemeldet, wenn alle Nudge-Versuche (pending_question ODER no_tool_used, siehe
/// NO_ACTION_RETRY_INSTRUCTIONS) verbraucht sind und die Antwort IMMER NOCH keine echte
/// Aktion belegt (kein Werkzeug-Aufruf, oder ein Datei-Schreiben ohne inhaltliche
/// Änderung). Statt die (möglicherweise erfundene) Erfolgsmeldung des Modells
/// kommentarlos als Ergebnis zu übernehmen, wird der Task ehrlich als nicht
/// verifizierbar gemeldet — live beobachtet 2026-07-10: Modell behauptete mehrfach
/// "fertig", auch nach mehreren unterschiedlichen Aufforderungen.
const RETRY_IGNORED_MESSAGE: &str = "Ich kann nicht bestätigen, dass diese Aufgabe wirklich \
    erledigt wurde — ich habe mehrmals versucht, ein echtes Werkzeug einzufordern, aber es \
    kam keine echte Aktion zustande. Bitte versuch es nochmal oder formulier die Aufgabe \
    anders.";

/// Einmaliges Nachfassen, wenn eine Antwort nach schon getaner Arbeit kein Werkzeug
/// mehr aufruft. Bis 0.1.237 beendete jede solche Antwort den Task, auch wenn sie nur
/// weitere Schritte ankündigte — live beobachtet 2026-07-20 über mehrere Tasks hinweg.
const POST_ACTION_NUDGE: &str = "Diese Antwort hat kein Werkzeug aufgerufen. Sind noch \
    Schritte offen, führe den nächsten JETZT aus. Ist alles erledigt, nenne das Ergebnis \
    ohne Ankündigung.";

/// Einmalig für die erste Runde eines Tasks, wenn der VORIGE Task exakt mit
/// RETRY_IGNORED_MESSAGE aufgegeben hat — bricht das beobachtete Muster, dass das
/// Modell seine eigene, bereits gescheiterte Vorgehensweise (erklären statt handeln)
/// aus dem Verlauf weiter imitiert, obwohl die neue Nachricht eine frische Anweisung
/// ist. Live beobachtet 2026-07-10: mehrere aufeinanderfolgende Tasks zum selben
/// Problem endeten alle in derselben Diagnose ohne Werkzeug-Aufruf.
const PREVIOUS_ATTEMPT_FAILED_INSTRUCTION: &str =
    "Letzter Versuch zu diesem Problem ist gescheitert. Keine Erklärung. Sofort ein Werkzeug aufrufen.";

/// Obergrenzen für die Aktions-Zusammenfassung am Task-Ende. Großzügig bemessen
/// (Kontextfenster von 143k+ Tokens macht die alten, knappen Werte unnötig).
const ACTION_SUMMARY_MAX_ITEMS: usize = 50;
const ACTION_COMMAND_MAX_CHARS: usize = 500;
const ACTION_FILE_MAX_CHARS: usize = 500;

/// Wie viele Aktions-Protokolle der Zusammenfassungs-Aufruf (`refresh_state_summary`)
/// vorgelegt bekommt. Der System-Prompt für die eigentliche Arbeit zeigt nur 5 —
/// die Zusammenfassung muss weiter zurückreichen, weil sie der einzige Ort ist, der
/// Belege über eine Verdichtung hinüberretten kann.
const STATE_ACTION_NOTES: usize = 8;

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
    /// Mitten in diesem Task eingesprochene Sätze des Nutzers. Nichts blockiert hier auf
    /// eine Antwort — die Sätze warten auf den nächsten Rundenrand, weil ein schon
    /// laufender Schritt nicht unterbrochen wird (siehe `apply_einsprueche`).
    einsprueche: EinspruchMap,
    /// Steht in dieser Runde ein frischer Einspruch des Nutzers im Verlauf. Solange das
    /// gesetzt ist, bekommt das Modell keinen Plan-Hinweis (der würde es genau in den
    /// Schritt zurückschubsen, den der Einspruch gerade infrage stellt) und stattdessen
    /// die Aufforderung, zuerst den Einspruch zu beantworten. Setzt `apply_einsprueche`,
    /// fällt am nächsten Rundenrand zurück.
    einspruch_frisch: bool,
    /// Aktueller Arbeitsplan (per setze_plan gesetzt), task-gebunden.
    current_plan: Option<plan::TaskPlan>,
    /// Schritt-Nummern, deren Fertigstellung das Modell schon ausgesprochen und deren
    /// Nachziehen wir schon verlangt haben — je Task einmal, damit derselbe Schritt nicht
    /// jede Runde erneut angemahnt wird. Leert sich, wenn der Plan neu gesetzt wird.
    plan_nachzug_erfolgt: Vec<usize>,
    /// Hinweis bei wiederholtem Werkzeug-Fehlschlag — wird EINMALIG an die nächste
    /// Anfrage angehängt (wie plan_reminder), nie als gefälschte user-Nachricht.
    pending_tool_failure_note: Option<String>,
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
    /// Denktext der letzten Modell-Runde, noch nicht in den Verlauf committed. Wird per
    /// `.take()` an den assistant-Turn dieser Runde gehängt (siehe
    /// `WireMessage::reasoning_content`) — nur der ERSTE assistant-Turn einer Runde
    /// bekommt ihn, sonst stünde derselbe Gedankengang mehrfach im Kontext.
    last_reasoning: Option<String>,
    /// Die Denk-SÄTZE dieses Tasks (einer pro Modell-Runde, mechanisch geschnitten —
    /// siehe `last_thought_sentence`). Am Task-Ende in den FactStore übernommen
    /// (`FactStore::add_decision_facts`). Das ist die einzige Art, wie Denktext bei
    /// Horst die Dauer eines Tasks überlebt: der Rohtext selbst wird nirgends gespeichert.
    thought_trace: Vec<String>,
    /// Einmalig beim Task-Start berechnet (siehe `looks_like_mutation_request`) —
    /// ändert sich für die Dauer des Tasks nicht, deshalb hier gecacht statt bei
    /// jedem Tool-Aufruf erneut (spart Embedding-Anfragen im heißen Pfad).
    is_mutation_request: bool,
    /// Einmalig beim Task-Start berechnet (siehe `looks_like_pure_question`) —
    /// wie `is_mutation_request` für die Dauer des Tasks gecacht.
    is_pure_question: bool,
    /// Einmalig beim Task-Start berechnet (siehe `looks_like_pure_acknowledgment`) —
    /// wie `is_pure_question` für die Dauer des Tasks gecacht. Dritte Kategorie neben
    /// Frage/Änderungsanfrage: reine Bestätigung ("Ja, so ist gut") braucht ebenfalls
    /// keine erzwungene Aktion.
    is_pure_acknowledgment: bool,
    /// Einmalig beim Task-Start berechnet — siehe Kommentar bei der Ableitung
    /// in `new()`. Steuert, ob die konsequente Plan-Phase automatisch aktiviert
    /// wird und ob der laufende Fakten-Scanner für diesen Task überhaupt aktiv
    /// ist.
    is_task_instruction: bool,
    /// Einmalig für die erste Runde gesetzt, wenn der VORIGE Task schon mit
    /// RETRY_IGNORED_MESSAGE aufgegeben hat (siehe previous_task_gave_up in `new()`)
    /// — danach per `.take()` geleert, wie pending_question_instruction.
    pending_previous_failure_note: Option<String>,
    /// True, wenn previous_task_gave_up beim Task-Start zutraf — lässt den
    /// Eskalationszähler nicht wieder bei 0 anfangen (siehe run_inner), damit nicht
    /// dieselben, bereits gescheiterten sanften Stufen erneut durchlaufen werden.
    skip_gentle_retries: bool,
    /// True, sobald dieser Task ehrlich mit RETRY_IGNORED_MESSAGE (oder einem der
    /// anderen give_up-Fälle in finish_task) aufgegeben hat — `run()` gibt das nach
    /// außen zurück, damit ipc.rs den Task EINMAL automatisch mit frisch verdichtetem
    /// Verlauf neu anstoßen kann (der Nutzer soll den Task nicht selbst neu abschicken
    /// müssen, siehe AUTO_REIGNITE_PREFIX in ipc.rs).
    gave_up: bool,
    /// True, wenn nach einem ehrlichen Aufgeben automatisch EIN Neuversuch folgt
    /// (siehe `auto_retry`-Parameter von `start_chat_task` in ipc.rs) — steuert in
    /// `finish_task`, ob die entmutigende RETRY_IGNORED_MESSAGE übrhaupt als Done an
    /// die UI geht: folgt sowieso sofort eine Rezündung mit echtem Ergebnis, muss der
    /// Nutzer die Zwischenmeldung nie sehen (live moniert 2026-07-11: "die hässliche
    /// Meldung... können wir dann wohl rausnehmen").
    auto_retry: bool,
    /// Vorausgewähltes Werkzeug-Rezept aus der Aufgaben-/Frageformulierung (listenbasiert,
    /// kein KI-Aufruf) — wird an Retry-Anweisungen angehängt, weil generische Aufforderungen
    /// ("Werkzeug aufrufen") nachweislich ignoriert werden, konkrete Werkzeugnamen aber
    /// durchdringen (live beobachtet 2026-07-10: erst die Stufe mit read_file/write_file
    /// brach die Erklär-Schleife).
    tool_recipe: Option<&'static str>,
}

/// Der DENK-SATZ einer Modell-Runde: der letzte abgeschlossene Satz des Gedankengangs,
/// mechanisch aus dem Rohtext geschnitten — kein KI-Aufruf dafür, und kein Zitat.
///
/// Warum der LETZTE Satz: ein Gedankengang endet mit der Entscheidung ("...also erst die
/// Datei lesen, dann schreiben"), nicht mit der Frage, die ihn eröffnet hat.
/// `None` bei Splittern ("OK.", "Hmm") — so kurze Fragmente wären im Fakten-Block Ballast.
fn last_thought_sentence(text: &str) -> Option<String> {
    const MIN_CHARS: usize = 12;
    const MAX_CHARS: usize = 220;
    const TERMINATORS: [char; 5] = ['.', '!', '?', '…', ':'];

    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();

    // Satzende von hinten suchen: ein Terminator, der nicht mitten in einer Zahl steht
    // (Versionsnummern wie "0.1.240" oder "3.5" wären sonst die Satzgrenze).
    let is_number_splitter = |index: usize| -> bool {
        chars[index] == '.'
            && index > 0
            && chars[index - 1].is_ascii_digit()
            && index + 1 < chars.len()
            && chars[index + 1].is_ascii_digit()
    };
    let mut end = None;
    for index in (0..chars.len()).rev() {
        if !TERMINATORS.contains(&chars[index]) || is_number_splitter(index) {
            continue;
        }
        end = Some(index);
        break;
    }
    // Gar kein Terminator im Text (abgebrochener Gedankengang): der letzte Textabschnitt
    // bis zum Zeilenende dient als Satz.
    let end_index = end.unwrap_or(chars.len() - 1);

    // Anfang dieses Satzes: das vorherige Satzzeichen oder der vorherige Zeilenumbruch.
    let mut begin = 0usize;
    for index in (0..end_index).rev() {
        if (TERMINATORS.contains(&chars[index]) || chars[index] == '\n')
            && !is_number_splitter(index)
        {
            begin = index + 1;
            break;
        }
    }

    let sentence: String = chars[begin..=end_index].iter().collect();
    let sentence = sentence.trim().to_string();
    if sentence.chars().count() < MIN_CHARS {
        return None;
    }

    // Zu lang: Kopf behalten. Ein 2000-Zeichen-Gedankengang wäre als Fakt unbrauchbar —
    // und ein langer wörtlicher Satz ist genau die Vorlage, die Horst gern nachspricht.
    let sentence_chars: Vec<char> = sentence.chars().collect();
    if sentence_chars.len() > MAX_CHARS {
        let head: String = sentence_chars[..MAX_CHARS].iter().collect();
        return Some(format!("{}…", head.trim_end()));
    }
    Some(sentence)
}

/// Stichwort-Fallback für `looks_like_mutation_request`, falls keine Embeddings
/// verfügbar sind. Erkennt grob, ob eine Nutzeranfrage eine Datei-/System-Mutation
/// erwarten lässt (ändern, erstellen, löschen, installieren, ...).
fn looks_like_mutation_request_keywords(text: &str) -> bool {
    const MUTATION_KEYWORDS: &[&str] = &[
        "änder", "aktualisier", "erstelle", "erzeuge", "lösch", "entferne", "installier",
        "deinstallier", "reparier", "behebe", "fixe", "schreibe", "verschiebe",
        "benenne um", "umbenenn", "kopiere", "downloade", "lade herunter", "aktiviere",
        "deaktiviere", "konfiguriere", "füge hinzu", "ergänze", "richte ein",
        "create", "delete", "remove", "install", "uninstall", "fix ", "write ",
        "update", "upgrade", "rename", "move ", "download", "modify", "edit ", "change",
    ];
    let lower = text.to_lowercase();
    MUTATION_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// Stichwort-Fallback für `looks_like_pure_question`, falls keine Embeddings
/// verfügbar sind. Bewusst eng gefasst: endet mit '?' oder beginnt mit einem
/// Fragewort — trifft aber auch bei Ausrufen wie "Wie geil das aussieht!" fälschlich
/// zu (live beobachtet 2026-07-10/11: genau das hat den no_tool_used-Check einmal
/// übersprungen und eine Halluzination durchgelassen). Deshalb nur noch Fallback,
/// primär entscheidet die semantische Prüfung.
fn looks_like_pure_question_keywords(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.ends_with('?') {
        return true;
    }
    let lower = trimmed.to_lowercase();
    const QUESTION_STARTERS: &[&str] = &[
        "wo ", "was ", "wie ", "warum ", "wieso ", "weshalb ", "welche", "wer ",
        "wann ", "wozu ", "woher", "wohin", "inwiefern",
    ];
    QUESTION_STARTERS.iter().any(|q| lower.starts_with(q))
}

/// Stichwort-Fallback für `looks_like_pure_acknowledgment`, falls keine Embeddings
/// verfügbar sind. Bewusst auf VOLLSTÄNDIGE (nicht Teil-)Übereinstimmung nach dem
/// Trimmen beschränkt — ein reines Prefix-/Contains-Match auf "ja"/"gut" würde sonst
/// bei "Ja, lösche die Datei" oder "Ändere das, ist gut lesbar so" fälschlich zuschlagen.
fn looks_like_pure_acknowledgment_keywords(text: &str) -> bool {
    let trimmed = text
        .trim()
        .trim_end_matches(['!', '.', '?'])
        .trim()
        .to_lowercase();
    const ACK_PHRASES: &[&str] = &[
        "ja", "jep", "jo", "ok", "okay", "passt", "passt so", "gut", "gut so", "super",
        "perfekt", "klasse", "top", "sehr gut", "alles gut", "alles klar", "läuft",
        "funktioniert", "sieht gut aus", "das passt", "das ist gut", "das reicht",
        "genau so", "so ist gut", "ja, so ist gut", "ja so ist gut", "danke",
        "vielen dank", "super, danke", "perfekt, danke", "passt jetzt", "genau",
    ];
    ACK_PHRASES.contains(&trimmed.as_str())
}

/// Referenz-Beispiele für reine Bestätigungen/Abschluss-Bemerkungen ohne
/// Handlungsbedarf — als DRITTE Kategorie neben Frage/Änderungsanfrage. Live
/// beobachtet 2026-07-12: "Ja, so ist gut." ist weder Frage noch Änderungsanfrage,
/// wurde aber vom no_mutation_yet-Retry-Zwang als "Modell stallt" fehlinterpretiert
/// und hat das Modell dazu gebracht, eine Aktion zu ERFINDEN (Schriftgröße geändert,
/// obwohl nichts zu tun war), nur um dem Werkzeug-Zwang nachzukommen.
const ACKNOWLEDGMENT_EXAMPLES: &[&str] = &[
    "Ja, so ist gut.",
    "Passt so.",
    "Perfekt, danke.",
    "Super, alles gut so.",
    "Ja, das reicht.",
    "Genau so, danke.",
    "Alles klar, danke dir.",
    "Sieht gut aus.",
    "Das ist gut, lass es so.",
];
const NON_ACKNOWLEDGMENT_EXAMPLES: &[&str] = &[
    "Ja, lösche die Datei.",
    "Ändere die Schriftgröße.",
    "Mach das bitte kleiner.",
    "Installier das Paket.",
    "Wo ist die Datei?",
    "Warum funktioniert das nicht?",
];

static ACK_REF: tokio::sync::OnceCell<(Vec<Vec<f32>>, Vec<Vec<f32>>)> =
    tokio::sync::OnceCell::const_new();

/// Erkennt, ob eine Nutzernachricht eine reine Bestätigung/Abschluss-Bemerkung ohne
/// Handlungsbedarf ist — semantisch per Embedding-Vergleich, mit Stichwort-Fallback,
/// falls der Embedding-Server nicht erreichbar ist. Ergänzt `looks_like_pure_question`
/// um die dritte Kategorie "braucht keine Aktion" (siehe ACKNOWLEDGMENT_EXAMPLES-Doku).
/// Bewusst OHNE Einbeziehung von Horsts vorheriger Nachricht: ein Versuch,
/// zusätzlich zu unterscheiden, ob die vorige Nachricht ein offenes Handlungsangebot
/// war, hat live eine echte Ablehnung ("Alles gut, ist automatisch dunkles Thema")
/// fälschlich als "Handlung nötig" umgedeutet (2026-07-12) — die reine, kontextlose
/// Klassifikation des aktuellen Textes hatte den Fall (und den davor: "ja" nach
/// "Soll ich die auch entfernen?" korrekt als Nicht-Bestätigung erkannt) bereits
/// richtig eingeordnet. Deshalb hier absichtlich einfach gehalten.
async fn looks_like_pure_acknowledgment(api_base: &str, text: &str) -> bool {
    match classify_semantic(api_base, text, &ACK_REF, ACKNOWLEDGMENT_EXAMPLES, NON_ACKNOWLEDGMENT_EXAMPLES).await {
        Some(result) => result,
        None => looks_like_pure_acknowledgment_keywords(text),
    }
}

/// Referenz-Beispiele für die semantische Klassifikation per Embedding-Vergleich
/// (BGE-M3 über den dedizierten Embedding-Server, siehe `AppConfig::embedding_url`).
/// Ersetzt die reinen Stichwort-Heuristiken oben dort, wo Embeddings verfügbar sind —
/// robuster gegen Fälle wie "Wie geil das aussieht!", die mit einem Fragewort beginnen,
/// aber keine Frage sind.
const MUTATION_EXAMPLES: &[&str] = &[
    "Ändere die Datei bitte.",
    "Lösche die alten Log-Dateien.",
    "Installiere das Paket.",
    "Benenne die Datei um.",
    "Erstelle ein neues Skript dafür.",
    "Behebe den Fehler im Code.",
    "Füge eine neue Funktion hinzu.",
    "Mach das schneller / mach das langsamer.",
];
const NON_MUTATION_EXAMPLES: &[&str] = &[
    "Was steht in der Datei?",
    "Erkläre mir den Code.",
    "Wie funktioniert das?",
    "Zeig mir den Inhalt.",
    "Wo waren wir zuletzt?",
    "Das sieht schon gut aus, danke.",
];
const QUESTION_EXAMPLES: &[&str] = &[
    "Wie geht das?",
    "Was bedeutet das?",
    "Wo ist die Datei?",
    "Wo waren wir zuletzt?",
    "Warum funktioniert das nicht?",
    "Wer hat das gemacht?",
    "Wann ist das passiert?",
    "Welche Möglichkeiten gibt es?",
];
const STATEMENT_EXAMPLES: &[&str] = &[
    "Wie geil das aussieht!",
    "Wie die Schüsse aufgebaut sind, ist voll super, aber das geht zu schnell.",
    "Wie du das gelöst hast, war klasse.",
    "Wow, richtig geil!",
    "Ändere die Datei bitte.",
    "Ja, mach das so.",
];

static MUTATION_REF: tokio::sync::OnceCell<(Vec<Vec<f32>>, Vec<Vec<f32>>)> =
    tokio::sync::OnceCell::const_new();
static QUESTION_REF: tokio::sync::OnceCell<(Vec<Vec<f32>>, Vec<Vec<f32>>)> =
    tokio::sync::OnceCell::const_new();

/// Embeddet jedes Beispiel einzeln; `None` sobald eines fehlschlägt (Server nicht
/// erreichbar) — dann bleibt der Cache leer und der nächste Aufruf versucht es erneut.
async fn embed_examples(api_base: &str, examples: &[&str]) -> Option<Vec<Vec<f32>>> {
    let mut out = Vec::with_capacity(examples.len());
    for e in examples {
        out.push(crate::api::embeddings::embed(api_base, e).await?);
    }
    Some(out)
}

fn best_cosine(target: &[f32], set: &[Vec<f32>]) -> f32 {
    set.iter()
        .map(|v| crate::api::embeddings::cosine(target, v))
        .fold(f32::MIN, f32::max)
}

/// Gemeinsame Klassifikations-Logik: `Some(true)`, wenn `text` semantisch näher an
/// den `positive`-Beispielen liegt als an den `negative`, `None` wenn keine
/// Embeddings verfügbar sind (Aufrufer fällt dann auf die Stichwort-Variante zurück).
async fn classify_semantic(
    api_base: &str,
    text: &str,
    cache: &'static tokio::sync::OnceCell<(Vec<Vec<f32>>, Vec<Vec<f32>>)>,
    positive: &'static [&'static str],
    negative: &'static [&'static str],
) -> Option<bool> {
    let (pos, neg) = cache
        .get_or_try_init(|| async {
            let pos = embed_examples(api_base, positive).await.ok_or(())?;
            let neg = embed_examples(api_base, negative).await.ok_or(())?;
            Ok::<_, ()>((pos, neg))
        })
        .await
        .ok()?;
    let target = crate::api::embeddings::embed(api_base, text).await?;
    Some(best_cosine(&target, pos) > best_cosine(&target, neg))
}

/// Erkennt, ob eine Nutzeranfrage eine Datei-/System-Mutation erwarten lässt —
/// semantisch per Embedding-Vergleich, mit Stichwort-Fallback (siehe
/// `looks_like_mutation_request_keywords`), falls der Embedding-Server nicht
/// erreichbar ist.
async fn looks_like_mutation_request(api_base: &str, text: &str) -> bool {
    match classify_semantic(api_base, text, &MUTATION_REF, MUTATION_EXAMPLES, NON_MUTATION_EXAMPLES).await {
        Some(result) => result,
        None => looks_like_mutation_request_keywords(text),
    }
}

/// Erkennt, ob eine Nutzernachricht selbst eine Frage ist — semantisch per
/// Embedding-Vergleich, mit Stichwort-Fallback (siehe
/// `looks_like_pure_question_keywords`), falls der Embedding-Server nicht
/// erreichbar ist.
async fn looks_like_pure_question(api_base: &str, text: &str) -> bool {
    match classify_semantic(api_base, text, &QUESTION_REF, QUESTION_EXAMPLES, STATEMENT_EXAMPLES).await {
        Some(result) => result,
        None => looks_like_pure_question_keywords(text),
    }
}

/// Wählt anhand von Stichworten das konkret passende Werkzeug für eine Aufgabe vor —
/// listenbasiert, erste zutreffende Regel gewinnt. Reihenfolge: speziell vor allgemein.
fn suggest_tool_recipe(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    const RULES: &[(&[&str], &str)] = &[
        (
            &["umbenenn", "benenne um", "heißen", "endung", "verschieb", "kopier",
              "lösch", "entfern", "rename", "move ", "copy ", "delete"],
            "run_shell (mv/cp/rm)",
        ),
        (
            &["installier", "deinstallier", "install"],
            "run_shell (apt)",
        ),
        (
            &["korrigier", "behebe", "bereinig", "reparier", "fixe", "fix ", "fehler",
              "stimm", "falsch", "kaputt", "geht nicht", "funktioniert nicht"],
            "erst read_file, dann edit_file",
        ),
        (
            &["änder", "ergänze", "füge hinzu", "aktualisier", "anpass", "passe an",
              "edit ", "update"],
            "erst read_file, dann edit_file",
        ),
        (
            &["erstelle", "erzeuge", "lege an", "leg an", "anleg", "schreibe",
              "create", "write "],
            "write_file",
        ),
        (
            &["such", "finde", "wo ist", "wo liegt", "search", "find "],
            "search_files oder search_in_files",
        ),
        (
            &["fenster", "klick", "button", "knopf", "dialog"],
            "lies_fenster, dann klicke_element",
        ),
        (
            &["merke", "merk dir"],
            "merke_dir",
        ),
        (
            &["internet", "aktuell", "neueste", "version"],
            "web_search",
        ),
    ];
    RULES
        .iter()
        .find(|(kws, _)| kws.iter().any(|k| lower.contains(k)))
        .map(|(_, recipe)| *recipe)
}

/// Hängt das vorausgewählte Werkzeug-Rezept an eine Anweisung an.
fn with_recipe(base: &str, recipe: Option<&'static str>) -> String {
    match recipe {
        Some(r) => format!("{base} Passendes Werkzeug: {r}."),
        None => base.to_string(),
    }
}

/// Schwellen für den semantischen Gedächtnis-Abruf. Live an einem dedizierten
/// BGE-M3-Embedding-Server gemessen (2026-07-10): unverwandte Einträge liegen bei
/// ~0,32–0,37 Ähnlichkeit, echte (aber wortfremde) Umformulierungen bei ~0,45–0,51 —
/// 0.4 trennt beide Cluster mit Puffer. Der alte Wert 0.5 war auf die verrauschten
/// Chat-Modell-Embeddings kalibriert (bevor ein dedizierter Embedding-Server konfiguriert
/// werden konnte, siehe `AppConfig::embedding_url`) und hätte mit BGE-M3 die meisten
/// echten Treffer knapp verfehlt. Maximal 3 Zusatz-Treffer, Gesamt-Deckel 5.
const SEMANTIC_RECALL_K: usize = 3;
const SEMANTIC_MIN_SIMILARITY: f32 = 0.4;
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
        einsprueche: EinspruchMap,
        plan_mode: bool,
        task_abort: Arc<std::sync::atomic::AtomicBool>,
        skill: Option<String>,
        auto_retry: bool,
    ) -> Result<Self> {
        // Tool-Definitionen und Validierung müssen synchron bleiben.
        validate::check_exhaustivity();

        let api_url = format!("{}{}", config.api_base, config.api_path);
        let mut client = LlmClient::new(
            api_url,
            config.api_key.clone(),
            config.model.clone(),
            config.temperature,
            config.top_p,
            config.top_k,
            config.reasoning_effort.clone(),
            10,
            NetworkPolicy::new(config.whitelist.clone(), config.blacklist.clone()),
            workspace,
        )?;
        // Dasselbe Flag, das unten die Shell-Kindprozesse killt, jetzt auch im Modell-Client:
        // ein Abbruch soll nicht nur den laufenden Befehl beenden, sondern auch die gerade
        // laufende Modell-Anfrage beenden — sonst liest der Stream die Antwort noch zu Ende.
        client.set_abort_flag(task_abort.clone());

        // Verlauf + Gedächtnis-Index aus dem geteilten Zustand lesen. Der aktuelle
        // User-Turn wurde von ipc.rs bereits an die Conversation angehängt.
        let (summary, turns, action_notes, restored_plan_steps, restored_plan_current) = {
            let c = conv.lock().unwrap();
            // Turns ohne Aktions-Protokolle (Nachahmungs-Gefahr); die Aktionen selbst
            // gehen als Notizen in den System-Prompt.
            (
                c.summary.clone(),
                c.turns_for_model(),
                c.recent_action_notes(5),
                c.plan_steps.clone(),
                c.plan_current,
            )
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

        // Letzte Antwort des VORIGEN Tasks (der letzte Turn ist immer die aktuelle
        // Nutzernachricht selbst, also den Assistenten-Turn davor nehmen). Daraus:
        // - Endete sie mit einer Frage? Dann ist die aktuelle Nutzernachricht vermutlich
        //   nur eine kurze Antwort darauf (z.B. "ja") — siehe PENDING_QUESTION_INSTRUCTION.
        // - Hat der vorige Task komplett aufgegeben? Rein technischer Abgleich auf unsere
        //   EIGENE, exakte Konstante RETRY_IGNORED_MESSAGE (eigener Systemmarker, kein
        //   Raten am KI-Wortlaut) — sonst fängt der neue Task wieder bei Stufe 1 der
        //   bereits nachweislich wirkungslosen Eskalationsleiter an (live 2026-07-10).
        let previous_assistant_text = turns
            .iter()
            .rev()
            .skip(1)
            .find(|t| t.role == "assistant")
            .and_then(|t| t.content.clone())
            .unwrap_or_default();
        let last_answer_was_question = previous_assistant_text.trim_end().ends_with('?');
        let previous_task_gave_up = previous_assistant_text.trim() == RETRY_IGNORED_MESSAGE;

        // Werkzeug-Vorauswahl für die Retry-Anweisungen: Bei einer Kurz-Antwort auf eine
        // offene Frage steht die Absicht in der Frage des Modells ("Soll ich das
        // beheben?"), nicht im "ja" — dann zuerst dort suchen.
        let tool_recipe = if last_answer_was_question {
            suggest_tool_recipe(&previous_assistant_text)
                .or_else(|| suggest_tool_recipe(&current_user_text))
        } else {
            suggest_tool_recipe(&current_user_text)
        };

        // Semantischer Zusatz-Abruf über Embeddings (Mutex nie über await halten).
        // Liefert der Server keine Embeddings (kein --embeddings-Flag, OpenRouter),
        // bleibt es still beim Stichwort-Abruf.
        if let Some(query_emb) =
            crate::api::embeddings::embed(config.embedding_url(), &current_user_text).await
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

        // Einmalig pro Task berechnet — siehe Felder is_mutation_request/is_pure_question.
        let is_mutation_request =
            looks_like_mutation_request(config.embedding_url(), &current_user_text).await;
        let is_pure_question =
            looks_like_pure_question(config.embedding_url(), &current_user_text).await;
        let is_pure_acknowledgment =
            looks_like_pure_acknowledgment(config.embedding_url(), &current_user_text).await;

        // Aufgaben-Erkennung: KEIN neuer Klassifikator nötig — eine Nachricht,
        // die weder reine Frage noch reine Bestätigung ist, ODER die explizit
        // wie eine Änderungsanfrage klingt, ist so gut wie immer eine echte
        // Aufgabenstellung. Live beobachtet (Snap-Beispiel, 2026-07-13): der
        // reine Kompaktierungs-Trigger kam bei kurzen bis mittellangen Aufgaben
        // nie zum Zug, sessions/facts.json blieb leer trotz vieler wichtiger
        // Zwischenergebnisse. Deshalb jetzt: Fakten-Erfassung beginnt SOFORT
        // bei Aufgaben-Erkennung, nicht erst bei einer eventuellen Kompaktierung.
        let is_task_instruction =
            is_mutation_request || (!is_pure_question && !is_pure_acknowledgment);

        // Ziel-Unveränderlichkeit: ein bereits gesetztes Ziel wird NIE durch eine
        // neue Nachricht überschrieben — nur ein bestätigter Aufgabenabschluss
        // (siehe finish_task) darf es leeren. Live beobachtet (SVP-Beispiel,
        // 2026-07-13): ohne diese Regel ersetzte eine inhaltsreiche Folgeantwort
        // ("Video Player möchte ich...") das eigentliche Ziel ("SVP installieren")
        // komplett. Reiner if-Check, kein KI-Aufruf — verzögert das sofortige
        // Schreiben aus Abschnitt A nicht.
        let facts = {
            let existing = FactStore::load(workspace);
            if existing.was_cancelled {
                // Sonderfall: die vorige Aufgabe wurde manuell abgebrochen,
                // diese Nachricht kommt direkt danach. Weder "Fortsetzung"
                // noch "neue Aufgabe" lässt sich hier über die üblichen
                // billigen Klassifikatoren zuverlässig entscheiden — live
                // beobachtet (SVP-Beispiel, 2026-07-13): eine Nachricht wie
                // "jetzt funktioniert es" nach einem Abbruch wurde als
                // is_task_instruction=false gewertet, das (fälschlich noch
                // offene) alte Ziel blieb stehen und lenkte Horst später in
                // eine unnötige Reparatur eines längst gelösten Problems.
                let result = classify_after_cancellation(&client, existing, &current_user_text).await;
                let _ = result.save(workspace);
                result
            } else if is_task_instruction {
                if existing.goal.is_some() {
                    existing
                } else {
                    let mut fresh = FactStore::reset_for_task(current_user_text.clone());
                    // watch_categories SOFORT mit dem Ziel festlegen, nicht
                    // erst beim ersten setze_plan/frage_nutzer — dieser Anker
                    // ist unzuverlässig, siehe Doku bei assess_task().
                    if let Some(categories) = assess_task(&client, &current_user_text).await {
                        fresh.watch_categories = categories;
                    }
                    let _ = fresh.save(workspace);
                    fresh
                }
            } else {
                existing
            }
        };

        // Laufende Fakten-Erfassung, Teil 1: die Nutzereingabe selbst scannen.
        // Inline statt gespawnt: es ist ohnehin ein KI-Aufruf wie assess_task/
        // assess_completion, kein Embedding-Roundtrip mehr, für den sich ein
        // Hintergrund-Spawn gelohnt hätte.
        if is_task_instruction && !facts.watch_categories.is_empty() {
            let goal_text = facts.goal.as_deref().unwrap_or(&current_user_text);
            let found = scan_for_facts(
                &client,
                goal_text,
                &facts.watch_categories,
                &facts.facts,
                &current_user_text,
            )
            .await;
            if !found.is_empty() {
                let mut store = FactStore::load(workspace);
                store.fuege_fakten_hinzu(found);
                let _ = store.save(workspace);
            }
        }

        let skill_names = crate::skills::list_skills();
        let system = tools::system_prompt(
            &titles,
            &recalled,
            &action_notes,
            &skill_names,
            &workspace.display().to_string(),
        );
        let history = ModelHistory::with_history(system, &facts, &summary, turns);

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
            einsprueche,
            einspruch_frisch: false,
            // Plan aus der Conversation wiederaufnehmen: eine automatische
            // Fortsetzung soll dort weitermachen, wo der vorige Task stand,
            // statt wieder bei Schritt 1 zu beginnen.
            current_plan: plan::TaskPlan::restore(restored_plan_steps, restored_plan_current),
            plan_nachzug_erfolgt: Vec::new(),
            pending_tool_failure_note: None,
            // Zusätzlich zum manuell aktivierten Plan-Modus-Button: bei jeder
            // erkannten Aufgabenstellung soll Horst konsequent (nicht nur
            // gelegentlich) erst über frage_nutzer/setze_plan gehen — das ist
            // der verlässliche Ankerpunkt, an dem assess_task() (siehe Task 5)
            // die watch_categories für den laufenden Fakten-Scanner festlegt.
            plan_mode_instruction: if plan_mode || is_task_instruction {
                Some(PLAN_MODE_INSTRUCTION.to_string())
            } else {
                None
            },
            forced_skill_instruction: skill.as_deref().and_then(|name| {
                crate::skills::read_skill(name).map(|content| {
                    format!(
                        "Der Nutzer hat die Anleitung \"{name}\" ausgewählt. Befolge \
                        sie:\n\n{content}"
                    )
                })
            }),
            pending_question_instruction: if last_answer_was_question {
                Some(with_recipe(PENDING_QUESTION_INSTRUCTION, tool_recipe))
            } else {
                None
            },
            browser_session: None,
            task_abort,
            last_reasoning: None,
            thought_trace: Vec::new(),
            pending_previous_failure_note: if previous_task_gave_up {
                Some(with_recipe(PREVIOUS_ATTEMPT_FAILED_INSTRUCTION, tool_recipe))
            } else {
                None
            },
            skip_gentle_retries: previous_task_gave_up,
            tool_recipe,
            gave_up: false,
            auto_retry,
            is_mutation_request,
            is_pure_question,
            is_pure_acknowledgment,
            is_task_instruction,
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
                facts_updated: false,
            });
            return;
        };

        let tokens_after = {
            let mut c = self.conv.lock().unwrap();
            c.take_oldest_for_compaction();
            c.set_summary(new_summary.clone());
            let _ = c.save();
            c.estimated_tokens()
        };

        // Stillgelegt (nicht gelöscht): die laufende, aufgabenbegleitende
        // Fakten-Erfassung (Aufgaben-Erkennung + assess_task + scan_for_facts)
        // deckt den Normalfall jetzt ab, bevor überhaupt kompaktiert wird.
        // update_fact_store bleibt als Sicherheitsnetz für
        // compact_after_give_up() bestehen (siehe dort).
        let facts_updated = false;

        let _ = self.tx.send(BackendMsg::CompactionEvent {
            id: self.task_id.clone(),
            folded_turns,
            tokens_before,
            tokens_after,
            old_summary: existing,
            new_summary,
            failed: false,
            facts_updated,
        });
    }

    /// Notfall-Verdichtung nach einem aufgegebenen Task: faltet den GESAMTEN Verlauf
    /// (nicht nur die älteste Hälfte) in die Zusammenfassung. Grund: Das Modell imitiert
    /// wörtliche Vorlagen aus dem Verlauf — erfundene Erfolgsberichte im Format der
    /// letzten echten Antwort, sogar die eigene Aufgeben-Meldung (live 2026-07-10 per
    /// Log belegt; mit frischem Verlauf arbeitete dasselbe Modell einwandfrei). Die
    /// Paraphrase der Zusammenfassung entfernt die wörtlichen Vorlagen; die Vorlagen
    /// stehen gerade in den NEUESTEN Turns, deshalb alles falten.
    async fn compact_after_give_up(&self) {
        let (old_turns, existing, tokens_before, folded_turns) = {
            let c = self.conv.lock().unwrap();
            if c.turns.is_empty() {
                return;
            }
            (c.turns.clone(), c.summary.clone(), c.estimated_tokens(), c.turns.len())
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
                facts_updated: false,
            });
            return;
        };

        let tokens_after = {
            let mut c = self.conv.lock().unwrap();
            // Nur die damals gesehenen Turns entfernen — was seither dazukam, bleibt.
            let n = folded_turns.min(c.turns.len());
            c.turns.drain(..n);
            c.set_summary(new_summary.clone());
            let _ = c.save();
            c.estimated_tokens()
        };

        let facts_updated = self.update_fact_store(&old_turns).await;

        let _ = self.tx.send(BackendMsg::CompactionEvent {
            id: self.task_id.clone(),
            folded_turns,
            tokens_before,
            tokens_after,
            old_summary: existing,
            new_summary,
            failed: false,
            facts_updated,
        });
    }

    /// Erzeugt per KI eine aktualisierte Zusammenfassung aus alter Summary + alten Turns.
    /// Schreibt den Stand fort, ohne den Verlauf zu falten — anders als `maybe_compact`,
    /// die nur bei großem Verlauf anspringt. Genau daran scheiterte es im SVP-Praxistest
    /// (20.07.2026): Nach einem Neustart blieb der Verlauf kurz, es kam nie wieder eine
    /// Verdichtung, und die eine Zusammenfassung von Stunden zuvor wurde über eine Stunde
    /// lang unverändert weitergereicht — samt einer darin gelandeten Falschbehauptung.
    ///
    /// Der Nachweis der geleisteten Arbeit kommt aus dem Aktions-Protokoll, nicht aus dem
    /// Antworttext. Live belegt 2026-10-28 (Doom-Klon): hier war `turns_for_model()` die
    /// Grundlage — genau die View, der die Aktions-Protokolle entfernt sind. Ein Task, der
    /// mit einem Werkzeugaufruf endet, hat darin gar keinen Inhalt mehr ("(ohne Textantwort
    /// beendet)"). Zusammen mit der Anweisung "behaupte nichts, was der Verlauf nicht
    /// belegt" blieb dem Modell damit nur, den ganzen Arbeitsstand zu streichen: im Fenster
    /// stand "Fertig und belegt: Nichts … der Startpunkt ist buchstäblich bei Null", und
    /// der Plan rückte auf Schritt 1 zurück. Die Belege standen die ganze Zeit in derselben
    /// Datei — als Aktions-Protokoll, das `recent_action_notes` liefert.
    /// Gibt den neuen Stand zurück, damit der Aufrufer ihn dem Nutzer zeigen kann
    /// (`ProgressNote`); `None`, wenn nichts fortgeschrieben wurde.
    async fn refresh_state_summary(&self) -> Option<String> {
        let (existing, turns, action_notes) = {
            let c = self.conv.lock().unwrap();
            (
                c.summary.clone(),
                c.turns_for_model(),
                // Mehr Notizen als der System-Prompt zeigt (5): die Zusammenfassung ist der
                // einzige Ort, der die Belege über eine Verdichtung hinüberretten kann —
                // nach ihr sind die zugehörigen Turns weg.
                c.recent_action_notes(STATE_ACTION_NOTES),
            )
        };
        if turns.is_empty() {
            return None;
        }

        let mut convo = String::new();
        for t in &turns {
            let who = if t.role == "user" { "Nutzer" } else { "Horst" };
            if let Some(content) = &t.content {
                convo.push_str(&format!("{who}: {content}\n"));
            }
        }
        let plan_state = self
            .current_plan
            .as_ref()
            .map(plan::TaskPlan::render)
            .unwrap_or_else(|| "(kein Plan gesetzt)".to_string());

        // Die Belege selbst: Horsts eigene Aufzeichnung ausgeführter Aktionen, ohne den
        // Marker "[Aktionen dieses Tasks …]" — das Format soll das Modell nicht nachahmen
        // können (siehe `turns_for_model`).
        let actions = if action_notes.is_empty() {
            "(keine Aktionen protokolliert)".to_string()
        } else {
            action_notes.join("\n")
        };

        let prompt = format!(
            "Bisheriger Stand:\n{existing}\n\nArbeitsplan:\n{plan_state}\n\n\
            Vom Runner protokollierte Aktionen (nachweislich ausgeführt, nicht vom Modell \
            behauptet):\n{actions}\n\n\
            Gesprächsverlauf:\n{convo}\n\n\
            Schreibe den Stand der Aufgabe fort. Halte ERGEBNISSE fest, nicht \
            Tätigkeiten — also was jetzt gilt, nicht was unternommen wurde. Halte fest:\n\
            - Was ist fertig, und woran ist das belegt\n\
            - Was ist über dieses System herausgefunden worden (Versionen, Pfade, \
            fehlende Komponenten)\n\
            - Was steht als Nächstes an, was ist noch offen\n\
            Der Aktions-Abschnitt oben ist die Aufzeichnung dessen, was tatsächlich \
            ausgeführt wurde: was dort steht, gilt als erledigt und als belegt. \
            Fehlender Antworttext ist KEIN Gegenbeweis — die meisten Tasks enden mit \
            einem Werkzeugaufruf und ohne Antworttext.\n\
            Nimm den bisherigen Stand unverändert auf, soweit ihn nichts Neues widerlegt. \
            Streiche nichts daraus, nur weil der Gesprächsverlauf es nicht noch einmal \
            zeigt. Behaupte NICHTS als erledigt, was weder der Aktions-Abschnitt noch der \
            Verlauf belegt. Keine Aussagen darüber, ob deine eigenen Werkzeuge \
            funktionieren.\n\
            Gib nur den Stand aus, ohne Einleitung."
        );
        let messages = vec![
            WireMessage::text(
                "system",
                "Du führst den Arbeitsstand einer laufenden Aufgabe nach — knapp, \
                konkret, ergebnisorientiert.",
            ),
            WireMessage::text("user", prompt),
        ];
        match self.client.chat_nebenanruf(messages).await {
            Ok(resp) => {
                let s = resp.content.unwrap_or_default().trim().to_string();
                if s.is_empty() {
                    return None;
                }
                {
                    let mut c = self.conv.lock().unwrap();
                    c.set_summary(s.clone());
                    let _ = c.save();
                }
                Some(s)
            }
            Err(e) => {
                warn!("Fortschreiben des Stands fehlgeschlagen: {e}");
                None
            }
        }
    }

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
            Fasse den bisherigen Verlauf zusammen. Halte ERGEBNISSE fest, nicht \
            Tätigkeiten — also was jetzt gilt, nicht was unternommen wurde. Behalte \
            dabei konkret:\n\
            - Wichtige Entscheidungen und ihre Begründung\n\
            - Namen von Dateien, Befehlen, Programmen, Versionen — so genau wie im Verlauf angegeben\n\
            - Was über dieses System herausgefunden wurde (Versionen, Pfade, fehlende Komponenten)\n\
            - Fehler und wie sie behoben wurden\n\
            - Den aktuellen Stand offener Aufgaben\n\
            - Erfolge nur als erledigt übernehmen, wenn ein Aktions-Block \
            ('[Aktionen dieses Tasks ...]') sie belegt — sonst als offen/gescheitert vermerken\n\
            - Keine Aussagen darüber, ob Horsts eigene Werkzeuge funktionieren\n\
            Lass weg: Smalltalk, Höflichkeitsfloskeln, Wiederholungen, vollständige \
            Code-Schnipsel oder Dateiinhalte.\n\
            Gib nur die Zusammenfassung aus, ohne Einleitung."
        );
        let messages = vec![
            WireMessage::text("system", "Du fasst Gesprächsverläufe präzise zusammen — Fakten und Details gehen vor Kürze."),
            WireMessage::text("user", prompt),
        ];
        match self.client.chat_nebenanruf(messages).await {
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

    /// Best-effort-Fakten-Update nach einer Kompaktierung: regelbasierte Kandidaten
    /// suchen, per KI abgleichen, bei Erfolg speichern. Gibt zurück, ob die Datei
    /// tatsächlich aktualisiert wurde (für `CompactionEvent.facts_updated`).
    async fn update_fact_store(&self, old_turns: &[WireMessage]) -> bool {
        let store = FactStore::load(&self.workspace);
        let candidates = crate::agent::fact_store::extract_candidates(old_turns);
        let Some(updated) = self.dedupe_and_merge_facts(&store, &candidates, old_turns).await
        else {
            return false;
        };
        match updated.save(&self.workspace) {
            Ok(()) => true,
            Err(e) => {
                warn!("Fakten-Datei konnte nicht gespeichert werden: {e}");
                false
            }
        }
    }

    /// Separater KI-Aufruf: gleicht rohe Kandidaten-Strings (regelbasiert erkannt)
    /// gegen den bestehenden FactStore ab, ergänzt nur wirklich Neues, markiert
    /// Überholtes explizit als erledigt statt es zu löschen. Bewusst NICHT mit
    /// `summarize()` kombiniert — trennt Zeit-/Formatrisiko der Prosa-Zusammenfassung
    /// von dem der strukturierten Fakten. Best effort: liefert `None` bei Fehlschlag
    /// oder kaputtem JSON, der Aufrufer lässt den FactStore dann unverändert.
    async fn dedupe_and_merge_facts(
        &self,
        store: &FactStore,
        candidates: &[String],
        old_turns: &[WireMessage],
    ) -> Option<FactStore> {
        if candidates.is_empty() {
            return None;
        }

        let mut convo = String::new();
        for t in old_turns {
            let who = if t.role == "user" { "Nutzer" } else { "Horst" };
            if let Some(c) = &t.content {
                convo.push_str(&format!("{who}: {c}\n"));
            }
        }

        // Entscheidungs-Sätze (komprimierter Denktext, siehe `FactStore::add_decision_facts`)
        // bleiben aus dem KI-Abgleich draußen: sie sind schon die dichte Endform eines
        // Gedankengangs, und ein vom Modell umformulierter Denk-Satz wäre genau die
        // wörtliche Vorlage, die Horst im Verlauf sonst imitiert. Sie werden unten
        // unverändert wieder angehängt.
        let (mergeable, preserved): (Vec<Fact>, Vec<Fact>) = store
            .facts
            .iter()
            .cloned()
            .partition(|f| f.category != crate::agent::fact_store::DECISION_CATEGORY);

        let existing_facts_json = serde_json::to_string(&mergeable).unwrap_or_default();
        let goal_line = store
            .goal
            .as_deref()
            .unwrap_or("(noch keins bekannt)");

        let prompt = format!(
            "Bekanntes Projektziel: {goal_line}\n\n\
            Bekannte Fakten (JSON): {existing_facts_json}\n\n\
            Neue Kandidaten-Textstellen aus dem aktuellen Gesprächsabschnitt:\n{candidates:?}\n\n\
            Gesprächsabschnitt:\n{convo}\n\n\
            Ergänze NUR wirklich neue, wichtige Fakten (Dateien, Entscheidungen, \
            Fehler+Behebung, offene Aufgaben) aus den Kandidaten/dem Abschnitt. \
            Markiere überholte bestehende Fakten explizit als erledigt (z.B. Text \
            mit \"[erledigt]\" ergänzen), lösche nie kommentarlos einen bestehenden \
            Fakt. Aktualisiere \"goal\" NUR, wenn eine eindeutige, explizite \
            Zielformulierung im Abschnitt steht — sonst gib das bekannte Ziel \
            unverändert zurück.\n\
            Antworte NUR mit einem JSON-Objekt exakt in dieser Form, ohne \
            Einleitung, ohne Markdown-Codeblock:\n\
            {{\"goal\": \"...\" oder null, \"facts\": [{{\"category\": \"...\", \"text\": \"...\"}}]}}"
        );

        let messages = vec![
            WireMessage::text(
                "system",
                "Du pflegst eine strukturierte Fakten-Liste präzise — nur echte \
                Ergänzungen, nie kommentarloses Löschen.",
            ),
            WireMessage::text("user", prompt),
        ];

        let raw = match self.client.chat_nebenanruf(messages).await {
            Ok(resp) => resp.content.unwrap_or_default(),
            Err(e) => {
                warn!("Fakten-Abgleich fehlgeschlagen: {e}");
                return None;
            }
        };

        let mut updated =
            parse_fact_store_json(&raw, store.watch_categories.clone(), store.was_cancelled)?;
        updated.facts.extend(preserved);
        // Der Abgleich schickt die ganze Liste neu — ohne Kappen würde er alte,
        // zugeschwollene Faktenbestände einfach weiterschreiben.
        updated.kappe_fakten();
        Some(updated)
    }

    /// Einmaliger KI-Aufruf zu Beginn der Plan-Phase (erster `setze_plan`- oder
    /// `frage_nutzer`-Aufruf einer Aufgabe): schätzt Aufgabengröße und legt fest,
    /// welche Art von Information für DIESE Aufgabe wichtig ist. Das Ergebnis
    /// (`watch_categories`) ist die Referenz für den danach rein
    /// embedding-basierten, laufenden Scanner — bewusst der EINZIGE KI-Aufruf
    /// in der ganzen laufenden Fakten-Erfassung, nicht pro Runde.
    /// KI-gestützte Abschluss-Prüfung (ersetzt das frühere blinde Leeren bei jedem
    /// `!give_up`-Abschluss): entscheidet, ob eine Aufgabe WIRKLICH fertig ist, oder
    /// ob die Abschluss-Antwort selbst nur eine offene Frage/Fortsetzung ist. Live
    /// beobachtet (SVP-Beispiel, 2026-07-13): eine eingebettete Rückfrage ohne
    /// `frage_nutzer` ließ den Runner-Task technisch normal enden, obwohl die
    /// Aufgabe inhaltlich nicht fertig war — `facts.json` wurde dabei fälschlich
    /// geleert. Best effort: bei Fehlschlag gilt die Aufgabe als fertig (gleiches
    /// Verhalten wie vorher), damit `facts.json` nie auf Dauer hängen bleibt.
    async fn assess_completion(&self, goal: &str, facts: &[Fact], done_text: &str) -> bool {
        let facts_json = serde_json::to_string(facts).unwrap_or_default();
        let prompt = format!(
            "Ziel: {goal}\n\n\
            Bisher gesammelte Fakten (JSON): {facts_json}\n\n\
            Antwort an den Nutzer, mit der diese Aufgabe gerade endet:\n{done_text}\n\n\
            Ist die Aufgabe damit abgeschlossen, oder wartet sie auf eine Antwort/\
            Fortsetzung (z.B. weil die Antwort selbst eine offene Frage enthält)? \
            Antworte NUR als JSON-Objekt exakt in dieser Form: {{\"done\": true|false}}"
        );
        let messages = vec![
            WireMessage::text(
                "system",
                "Du beurteilst nüchtern, ob eine Aufgabe wirklich abgeschlossen ist.",
            ),
            WireMessage::text("user", prompt),
        ];
        let raw = match self.client.chat_nebenanruf(messages).await {
            Ok(resp) => resp.content.unwrap_or_default(),
            Err(e) => {
                warn!("Abschluss-Einschätzung fehlgeschlagen: {e}");
                return true;
            }
        };
        let cleaned = strip_json_fence(&raw);
        #[derive(serde::Deserialize)]
        struct Parsed {
            done: bool,
        }
        serde_json::from_str::<Parsed>(cleaned).map(|p| p.done).unwrap_or(true)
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

    /// Hauptschleife: LLM aufrufen, Tool-Calls abarbeiten, Antwort senden. Rückgabe:
    /// true, wenn dieser Task ehrlich aufgegeben hat (siehe `gave_up`) — ipc.rs nutzt
    /// das, um EINMAL automatisch neu anzustoßen.
    pub async fn run(mut self) -> bool {
        if let Err(e) = self.run_inner().await {
            let _ = self.tx.send(BackendMsg::Error {
                id: self.task_id.clone(),
                message: format!("Interner Fehler: {e}"),
            });
            return false;
        }
        self.gave_up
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
    /// `give_up`: dieser Task endet mit RETRY_IGNORED_MESSAGE (alle Eskalationsstufen
    /// ignoriert). Dann MUSS die Verdichtung VOR dem Done-Signal fertig sein — sonst
    /// kann der Nutzer (oder ein automatisierter Client) die nächste Nachricht schon
    /// abschicken, während der alte, vergiftete Verlauf noch unverdichtet dasteht, und
    /// der neue Task startet wieder mit den wörtlichen Kopiervorlagen (live 2026-07-10
    /// per Race Condition nachgewiesen: compact_after_give_up lief nach dem Done noch,
    /// der nächste Task hatte den alten Verlauf schon gelesen).
    /// Denktext einer Modell-Runde weiterverarbeiten: den Rohtext für den assistant-Turn
    /// dieser Runde bereithalten (per `.take()` bei den commit_-Aufrufen) und den
    /// DENK-SATZ dieser Runde für die FactStore-Übernahme am Task-Ende vormerken.
    ///
    /// Der Rohtext verlässt den Runner nie auf dem Weg nach außen: er geht an die letzten
    /// zwei assistant-Turns (siehe `keep_recent_reasoning` in `history.rs`) und live als
    /// `BackendMsg::ReasoningDelta` an die Denk-Leiste. Geschrieben wird davon nichts —
    /// im FactStore landet ausschließlich der geschnittene Satz.
    fn record_reasoning(&mut self, reasoning: Option<String>) {
        let Some(text) = reasoning else {
            return;
        };
        if let Some(sentence) = last_thought_sentence(&text) {
            self.thought_trace.push(sentence);
        }
        self.last_reasoning = Some(text);
    }

    /// Denk-Sätze dieses Tasks in den FactStore übernehmen (siehe
    /// `FactStore::add_decision_facts`). Läuft am Task-Ende VOR der Verdichtung und vor
    /// dem evtl. FactStore-Leeren: einer noch offenen Aufgabe (auch nach einem Aufgeben,
    /// wo automatisch neu angestoßen wird) bleiben ihre bisherigen Entscheidungen erhalten;
    /// eine wirklich abgeschlossene Aufgabe wird mitsamt ihrer Fakten verworfen — das ist
    /// die bestehende FactStore-Regel, daran ändert der Denktext nichts.
    ///
    /// Nur für echte Aufgabenstellungen (`is_task_instruction`): bei einer plauschen
    /// Wissensfrage wären Denk-Sätze im System-Prompt der nächsten Aufgabe bloßer Ballast.
    /// Kein zusätzlicher KI-Aufruf dafür — die Sätze sind ja schon da.
    fn commit_thought_facts(&mut self) {
        if !self.is_task_instruction || self.thought_trace.is_empty() {
            return;
        }
        let mut store = FactStore::load(&self.workspace);
        if !store.add_decision_facts(&self.thought_trace) {
            return;
        }
        if let Err(e) = store.save(&self.workspace) {
            warn!("Denk-Sätze konnten nicht im FactStore gespeichert werden: {e}");
        }
    }

    /// Setzt die für diesen Task eingereihten Einsprüche des Nutzers ein: jeder Satz wird
    /// ein echter user-Turn, in der laufenden Modell-History UND im persistenten Verlauf
    /// (der nächste Task soll denselben Satz lesen). Die Karte wird dabei geleert, damit
    /// derselbe Satz nicht in zwei Runden doppelt steht.
    ///
    /// Als echter Turn und nicht als System-Prompt-Anhang: ein Anhang wurde von den kleinen
    /// Modellen wiederholt ignoriert, weil er für sie nie eine Nachricht war — dasselbe
    /// Muster wie bei `commit_user_nudge` (live beobachtet 2026-07-12). Der Kopfzusatz
    /// markiert den Turn als Korrektur mitten in der Aufgabe; ohne ihn liest ein schwaches
    /// Modell den Satz als neue Aufgabe und lässt die laufende liegen.
    ///
    /// Der Nachsatz in demselben Turn ist die Antwort auf den Lauf vom 16.12.2026: vier
    /// Einsprüche standen als echte user-Turns im Verlauf (Nachrichten 298, 331, 386, 397
    /// von 446) und das Modell hat 49 Runden lang einfach seinen Plan weiterabgearbeitet.
    /// Die Nachfrage, was der Satz für den laufenden Schritt heißt, steht deshalb direkt
    /// an der Einspruch-Nachricht — nicht als separater Turn und nicht am System-Prompt,
    /// denn der steht ganz vorn im Prompt und wird bei 240.000 Tokens am schlechtesten
    /// gelesen. Gibt die Anzahl der eingesetzten Sätze zurück.
    fn apply_einsprueche(&mut self) -> usize {
        let eingesprochen = self
            .einsprueche
            .lock()
            .unwrap()
            .remove(&self.task_id)
            .unwrap_or_default();
        let anzahl = eingesprochen.len();
        for text in eingesprochen {
            self.history.commit_user_nudge(format!(
                "EINSPRUCH DES NUTZERS — mitten in deiner laufenden Aufgabe, keine neue Aufgabe: {text}\n\
                 Was ändert dieser Satz an deinem nächsten Schritt? Antworte darauf, bevor du \
                 weitermachst, und halt dich in dieser Runde nicht an deinem Plan fest."
            ));
            {
                let mut c = self.conv.lock().unwrap();
                c.push_user(&text);
                let _ = c.save();
            }
            let _ = self.tx.send(BackendMsg::Injected { id: self.task_id.clone(), text });
        }
        if anzahl > 0 {
            self.einspruch_frisch = true;
        }
        anzahl
    }

    async fn finish_task(&mut self, done_text: String, conversation_text: &str, give_up: bool) -> Result<()> {
        self.commit_thought_facts();
        self.history.commit_final_text(done_text.clone(), self.last_reasoning.take());
        // done_text wird unten (BackendMsg::Done) per Wert verschoben — für die
        // Abschluss-Prüfung danach brauchen wir eine eigene Kopie.
        let done_text_for_completion_check = done_text.clone();

        {
            let mut c = self.conv.lock().unwrap();
            c.push_assistant(conversation_text);
            let _ = c.save();
        }

        if give_up {
            self.gave_up = true;
            self.compact_after_give_up().await;
        }

        // Token-Zählung der Nebenaufrufe nachgeben, BEVOR die Antwort rausgeht — sonst
        // stünde die Gesamtsumme im Fenster erst, während die Aufgabe schon als beendet
        // gemeldet ist.
        self.flush_usage(false);

        // Folgt sowieso sofort eine automatische Rezündung (siehe auto_retry-Feld),
        // sieht der Nutzer die entmutigende Zwischenmeldung nie — nur das Endergebnis
        // der Rezündung zählt für ihn. Intern bleibt alles unverändert (Verlauf,
        // Kompaktierung, gave_up-Flag), nur der UI-sichtbare Done-Versand entfällt.
        if !(give_up && self.auto_retry) {
            let _ = self.tx.send(BackendMsg::Done {
                id: self.task_id.clone(),
                text: done_text,
            });
        }

        if !give_up {
            // Nur leeren, wenn diese Aufgabe überhaupt als Aufgabenstellung
            // erkannt wurde — sonst würde ein reiner Frage-Task versehentlich
            // Fakten einer noch laufenden vorigen Aufgabe löschen. Und selbst
            // dann NICHT blind leeren: erst per KI prüfen, ob die Aufgabe
            // wirklich fertig ist, oder ob diese Abschluss-Antwort selbst nur
            // eine offene Frage/Fortsetzung ist (siehe assess_completion-Doku,
            // Live-Fund SVP-Beispiel 2026-07-13).
            if self.is_task_instruction {
                let store = FactStore::load(&self.workspace);
                if let Some(goal) = store.goal.clone() {
                    let done = self
                        .assess_completion(&goal, &store.facts, &done_text_for_completion_check)
                        .await;
                    if done {
                        let _ = FactStore::clear().save(&self.workspace);
                    }
                }
            }
            // Verlauf bei Bedarf verdichten (nach dem Senden, blockiert nicht).
            self.maybe_compact().await;
        }

        // Abschluss-Prüfung und Nachverdichtung oben haben selbst Model-Anfragen gekostet
        // — auch die gehören in die Gesamtsumme.
        self.flush_usage(false);
        Ok(())
    }

    /// Abschluss-Pfad für einen vom Nutzer manuell abgebrochenen Task.
    ///
    /// Vorher gab es diesen Weg nicht: `Cancel` hat den Task-Task per `JoinHandle::abort()`
    /// an seinem aktuellen Await-Punkt abgewürgt, damit fiel der ganze Runner mitsamt
    /// seinem Zustand einfach weg — keine Denk-Sätze im FactStore (`commit_thought_facts`),
    /// kein assistant-Turn in der Conversation (was in dieser Task-Runde schon getan wurde,
    /// fehlte ab da für den nächsten Task), keine Token-Meldungen der Nebenaufrufe.
    ///
    /// Bewusst NICHT einfach `finish_task(.., give_up: false)`:
    /// - Done wird nicht geschickt — `ipc.rs` meldet "Abgebrochen." sofort, damit das
    ///   Fenster nicht nach einer Modell-Runde wartet. Zwei Done für denselben Task wäre
    ///   eine doppelte Meldung im Chat.
    /// - Keine Abschluss-Prüfung (`assess_completion`): die würde den FactStore leeren,
    ///   wenn das Modell "Abgebrochen." als erledigt liest — dabei hat der Nutzer die
    ///   Aufgabe mitten drin gestoppt, ihre Fakten müssen für einen späteren Anlauf bleiben.
    ///   Kostet außerdem eine Modell-Anfrage für etwas, das gerade gestoppt wurde.
    /// - Keine Verdichtung: vertagt sich von selbst auf den nächsten Task.
    async fn finish_cancelled(&mut self, conversation_text: &str) -> Result<()> {
        self.commit_thought_facts();
        self.history
            .commit_final_text(CANCELLED_MESSAGE.to_string(), self.last_reasoning.take());
        {
            let mut c = self.conv.lock().unwrap();
            c.push_assistant(conversation_text);
            let _ = c.save();
        }
        self.flush_usage(false);
        warn!("Task manuell abgebrochen — Abschluss-Pfad gelaufen (Denk-Sätze, Verlauf, Tokens)");
        Ok(())
    }

    /// Wurde dieser Task vom Nutzer abgebrochen? Prüft das Flag, das `ipc.rs` bei
    /// `Cancel` setzt — dasselbe Flag, das schon die Shell-Kindprozesse killt.
    fn cancelled(&self) -> bool {
        self.task_abort.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Token-Zählung aller Modell-Anfragen seit der letzten Meldung an die UI geben.
    ///
    /// Der Client führt Buch über jede Anfrage, die er gemacht hat (`take_usage_log`) —
    /// deshalb sind hier auch die Nebenaufrufe dabei, die sonst nirgends auftauchen:
    /// Fakten-Scan, Abschluss-Prüfung, Verdichtung, und verworfene Retry-Runden.
    /// `main_round` heißt: die letzte dieser Anfragen ist die soeben beendete
    /// Haupt-Runde — nur deren Ausgabe-Tokens rasten die Schritt-Anzeige ein.
    fn flush_usage(&self, main_round: bool) {
        let log = self.client.take_usage_log();
        let last_index = log.len().saturating_sub(1);
        for (index, usage) in log.iter().enumerate() {
            self.send_usage(usage, !(main_round && index == last_index));
        }
    }

    fn send_usage(&self, usage: &UsageInfo, side_call: bool) {
        let _ = self.tx.send(BackendMsg::Usage {
            id: self.task_id.clone(),
            round_tokens: usage.completion_tokens,
            all_tokens: usage.total(),
            side_call,
        });
    }

    async fn run_inner(&mut self) -> Result<()> {
        let tools = tools::tool_definitions();

        // Wiederholungs-Schutz : identische Aktionen in Folge
        // werden erst gebremst, dann abgebrochen. Keine feste Schrittgrenze — Horst
        // läuft, bis er eine echte Antwort hat oder ehrlich aufgibt.
        let mut tracker = action_tracker::ActionTracker::default();
        let mut last_result_ok: bool = true; // erste Iteration: kein vorheriger Fehler
        // Ergebnis der vorigen Runde — zusammen mit dem Fingerprint erkennt der Tracker
        // damit Wiederholungen, die nachweislich nichts Neues liefern.
        let mut last_result_content = String::new();

        // Namen der Werkzeuge, deren letzte Aufrufe fehlschlugen (Validierung oder
        // Ausführung) — Häufigkeits-Fenster für `is_repeated_tool_failure`.
        let mut recent_failures: Vec<String> = Vec::new();
        let mut tool_failure_nudges: usize = 0;
        // Einmaliges Nachfassen, wenn eine Antwort nach getaner Arbeit ohne Werkzeug kommt.
        let mut post_action_nudges: usize = 0;

        // Aktions-Protokoll für die Conversation: was wurde angefasst, was lief.
        let mut files_touched: Vec<String> = Vec::new();
        let mut commands_run: Vec<String> = Vec::new();
        // Inhalt jeder von write_file/edit_file angefassten Datei VOR dem ersten
        // Zugriff in diesem Task (None = Datei existierte vorher nicht). Damit lässt
        // sich am Task-Ende nachweisen, ob wirklich etwas geändert wurde, statt dem
        // Modell nur zu glauben, dass ein erfolgreicher Tool-Aufruf automatisch eine
        // echte Änderung bedeutet — ein Aufruf mit unverändertem Inhalt zählt sonst
        // fälschlich als Beleg. Live beobachtet 2026-07-10: Modell behauptete zweimal
        // hintereinander "fertig", ohne je write_file aufgerufen zu haben; dieser
        // Schnappschuss-Vergleich fängt zusätzlich den Fall ab, dass ein Tool zwar
        // LÄUFT, aber keine echte Änderung bewirkt.
        let mut pre_edit_snapshots: std::collections::HashMap<String, Option<String>> =
            std::collections::HashMap::new();
        // Zusätzlicher Beleg für den no_tool_used-Retry (siehe unten): erfolgreiche
        // Aufrufe abgeschlossener, in sich stehender Werkzeuge zählen ebenfalls als
        // "wirklich etwas getan" — nur reine Zustands-Lese-Werkzeuge (read_file,
        // list_dir, search_files, search_in_files, view_image, lies_fenster) zählen
        // bewusst NICHT, weil genau die einer noch ausstehenden Datei-Mutation
        // vorausgehen können (die Lücke, die dieser Fix ursprünglich schließen sollte —
        // Modell liest eine Datei, schreibt sie aber nie).
        let mut other_tool_used = false;

        // Hinweis: Der Verdichtungs-Aufruf (summarize) meldet bewusst keine Usage —
        // kein Task-Bezug, selten.

        // Gemeinsamer Zähler für BEIDE Retry-Gründe unten (pending_question,
        // no_tool_used) — maximal MAX_NO_ACTION_RETRIES Versuche pro Task, unabhängig
        // davon, welcher der beiden Gründe gerade zutrifft (verhindert, dass beide
        // Mechanismen NACHEINANDER je eigene Versuche bekommen und sich aufsummieren).
        // Jeder Versuch nutzt einen ANDEREN Ansatz aus NO_ACTION_RETRY_INSTRUCTIONS,
        // nicht denselben Hinweis mehrfach. Nach Ausschöpfung: RETRY_IGNORED_MESSAGE
        // statt einer möglicherweise erfundenen Erfolgsmeldung. Zwischenversuche
        // bleiben für den Nutzer unsichtbar (app.js leert die Antwort-Blase pro Runde,
        // statt sie anzuhäufen) — live beobachtet 2026-07-10: mit früherer Version
        // (1 Retry, jede Runde eigene Blase) sah der Nutzer bei kompoundierten
        // Retries die Antwort mehrfach hintereinander.
        // Springt direkt zu einer schärferen Eskalationsstufe, wenn der VORIGE Task
        // schon komplett aufgegeben hat (skip_gentle_retries) — die sanften ersten
        // Stufen ("jetzt aufrufen") haben dort schon nachweislich nicht gewirkt.
        let mut retry_attempt: usize = if self.skip_gentle_retries { 2 } else { 0 };
        // Zählt aufeinanderfolgende erfolglose Runden (Werkzeug-Fehlschlag ODER
        // untätige Runde), unabhängig davon, welcher der Mechanismen oben gerade
        // greift — auf 0 bei jedem Erfolg. Geht als `retry_streak` über IPC raus,
        // damit app.js ab einer Schwelle die Einzel-Fehlermeldungen ausblenden und
        // durch kurze Zwischenmeldungen ersetzen kann, statt den Chat mit jedem
        // gescheiterten Versuch zu überladen (Nutzer-Feedback 2026-07-11).
        let mut retry_streak: usize = 0;

        // Verlaufstext für einen manuellen Abbruch: die bis dahin protokollierten Aktionen,
        // damit der nächste Task weiß, was in dieser Aufgabe schon getan wurde — genau wie
        // bei einer normalen Antwort. Ohne diesen Text fehlt dem nächsten Task die halbe
        // Arbeit, die der abgebrochene Task schon geleistet hat.
        let cancelled_conv_text = |files: &[String], commands: &[String]| -> String {
            match action_summary(files, commands) {
                Some(a) => format!("{CANCELLED_MESSAGE}\n\n{a}"),
                None => CANCELLED_MESSAGE.to_string(),
            }
        };

        loop {
            // Manueller Abbruch: an jedem Prüfpunkt dieser Schleife wird der Task über
            // denselben Abschluss-Pfad beendet wie eine normale Antwort (Denk-Sätze im
            // FactStore, assistant-Turn im Verlauf, Token-Meldungen). Vorher wurde er
            // stattdessen per `JoinHandle::abort()` abgewürgt und dieser Abschluss fiel
            // komplett weg — siehe `finish_cancelled`.
            if self.cancelled() {
                let conv_text = cancelled_conv_text(&files_touched, &commands_run);
                self.finish_cancelled(&conv_text).await?;
                return Ok(());
            }

            // Einspruch des Nutzers: was während des gerade beendeten Schritts eingetroffen
            // ist, kommt jetzt in den Verlauf — nach dem Schritt, der schon lief, und vor
            // der nächsten Modell-Anfrage, damit das Modell den Satz in seiner eigenen
            // nächsten Antwort berücksichtigen kann statt ihn als neue Aufgabe zu sehen.
            // Der Frisch-Schalter gilt genau diese Runde über (auch über deren
            // Retry-Versuche hinweg) und fällt hier am nächsten Rundenrand zurück.
            self.einspruch_frisch = false;
            self.apply_einsprueche();

            // Merken, BEVOR chat_with_recovery die Instruktion per `.take()` konsumiert —
            // nur so lässt sich hinterher feststellen, ob diese Runde damit angestoßen wurde.
            let had_pending_question = self.pending_question_instruction.is_some();
            let response = self.chat_with_recovery(&tools).await?;

            // Zweiter Prüfpunkt: der Abbruch kam mitten in dieser Modell-Runde. Die halbe
            // Antwort wird nicht mehr ausgewertet — kein Werkzeug wird angestoßen, kein Text
            // gilt als Ergebnis, aber der Denktext dieser Runde geht in den FactStore.
            if self.cancelled() {
                self.record_reasoning(response.reasoning);
                self.flush_usage(response.usage.is_some());
                let conv_text = cancelled_conv_text(&files_touched, &commands_run);
                self.finish_cancelled(&conv_text).await?;
                return Ok(());
            }

            // Denktext dieser Runde: der Rohtext wird nur an den assistant-Turn dieser
            // Runde gehängt (per `.take()` bei den commit_-Aufrufen), der DENK-SATZ geht
            // in den Später-Verlauf dieses Tasks. Teil-Move: `response.reasoning` wird
            // hier herausgenommen, die übrigen Felder bleiben benutzbar.
            self.record_reasoning(response.reasoning);

            // Token-Zählung an die UI, pro Runde — damit "Gesamt" jede Runde und jeden
            // Nebenaufruf zählt, nicht nur die Schlussrunde. Ohne echte Server-Usage gibt
            // es keine Haupt-Runde einzurasten (die live getickte Näherung bleibt stehen).
            self.flush_usage(response.usage.is_some());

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

                // Ein bereits offenes Ziel (laufende, noch nicht abgeschlossene Aufgabe
                // im FactStore) hebt die is_pure_question/is_pure_acknowledgment-
                // Ausnahme unten auf. Live beobachtet (SVP-Diagnose-Session,
                // 2026-07-14): kurze Antworten wie "ok" wurden als reine Bestätigung
                // gewertet und dadurch von der Werkzeug-Erzwingung ausgenommen — das
                // Modell hat daraufhin unbelegte Behauptungen ("Ich habe das Problem
                // gefunden!") ohne jeden Tool-Aufruf geliefert, mehrfach hintereinander.
                // Rein technische Prüfung (FactStore.goal.is_some(), bereits vorher
                // gespeicherter Zustand), kein zusätzliches Raten am Wortlaut der
                // aktuellen Nachricht.
                let pure_question_or_ack_exempt = (self.is_pure_question
                    || self.is_pure_acknowledgment)
                    && FactStore::load(&self.workspace).goal.is_none();

                // Ob im gesamten bisherigen Task schon irgendeine echte Mutation oder ein
                // sonstiges abgeschlossenes Werkzeug lief — vorgezogen aus dem no_tool_used-
                // Zweig unten, weil der pending_question-Zweig direkt darunter dieselbe
                // Prüfung jetzt ebenfalls braucht (siehe dortiger Kommentar).
                let real_file_change = files_touched.iter().any(|p| {
                    let current = crate::fs::path::resolve_workspace_path(&self.workspace, p)
                        .ok()
                        .and_then(|full| std::fs::read_to_string(full).ok());
                    let before = pre_edit_snapshots.get(p).cloned().flatten();
                    current != before
                });
                let no_mutation_yet = commands_run.is_empty()
                    && !other_tool_used
                    && (files_touched.is_empty() || !real_file_change);

                // Offener Plan = der Task ist nachweislich noch nicht am Ende, egal wie
                // viel in dieser Runde schon lief. Fängt den Fall ab, dass die Antwort
                // die restlichen Schritte nur ankündigt und der Task trotzdem als
                // erledigt gilt (live beobachtet 2026-07-20). Rein struktureller Test
                // am gespeicherten Planstand, kein Raten am Wortlaut.
                let plan_unfinished = self
                    .current_plan
                    .as_ref()
                    .is_some_and(|p| p.current() < p.steps().len());

                // War diese Runde durch PENDING_QUESTION_INSTRUCTION angestoßen (Antwort
                // auf eine offene Frage) und trotzdem wieder kein Werkzeug aufgerufen?
                // Rein technische Prüfung (tool_calls leer) — kein Raten am Wortlaut.
                // Ausnahme: Ist die AKTUELLE Nutzernachricht selbst eine Frage
                // (looks_like_pure_question), ist ein Retry sinnlos — eine Frage
                // bestätigt so gut wie nie eine zuvor vorgeschlagene Aktion, im
                // Unterschied zu kurzen Bestätigungen wie "ja"/"ok" (die bleiben
                // riskant und werden weiterhin geprüft). Genau EIN Retry mit
                // verschärftem Hinweis, danach normal weiter.
                // Zusätzliche Ausnahme (live beobachtet 2026-07-11): lief in diesem Task
                // schon eine echte Mutation (no_mutation_yet == false), war die vorige
                // Antwort keine echte offene Rückfrage mehr, sondern eine normale
                // Abschluss-Nachfrage ("Soll ich noch etwas tun?") — die endet ebenfalls
                // mit "?" und hätte sich sonst selbst endlos erneut angestoßen, sobald die
                // nächste Antwort wieder mit "?" endete. Ohne echte Mutation bleibt die
                // Prüfung wie bisher scharf, weil dort ein echter Stillstand vorliegt.
                if had_pending_question
                    && !is_empty
                    && retry_attempt < MAX_NO_ACTION_RETRIES
                    && !pure_question_or_ack_exempt
                    && no_mutation_yet
                {
                    // War schon eine Datei angefasst (aber wirkungslos), passt die
                    // No-Op-Reihe besser als "kein Werkzeug benutzt" — siehe
                    // NO_OP_EDIT_RETRY_INSTRUCTIONS-Kommentar oben.
                    let instructions: &[&str; MAX_NO_ACTION_RETRIES] = if files_touched.is_empty()
                    {
                        &NO_ACTION_RETRY_INSTRUCTIONS
                    } else {
                        &NO_OP_EDIT_RETRY_INSTRUCTIONS
                    };
                    // Gescheiterte Antwort als echten assistant-Turn committen, danach
                    // die Eskalationszeile als echten NEUEN user-Turn — nicht mehr nur
                    // an den System-Prompt anhängen. Ohne das sah das Modell seine eigene
                    // vorige Antwort nie und wiederholte denselben Fehler unwissend
                    // (siehe commit_user_nudge-Doku in history.rs).
                    self.history.commit_final_text(text.clone(), self.last_reasoning.take());
                    self.history.commit_user_nudge(with_recipe(
                        instructions[retry_attempt],
                        self.tool_recipe,
                    ));
                    retry_attempt += 1;
                    retry_streak += 1;
                    // UI-Signal: neue Runde beginnt (Antwort-Blase wird in app.js
                    // geleert statt angehäuft — Zwischenversuche bleiben unsichtbar).
                    let _ = self.tx.send(BackendMsg::RoundStart {
                        id: self.task_id.clone(),
                        reason: "pending_question".to_string(),
                        retry_streak,
                    });
                    continue;
                }

                // Noch keine einzige Mutation und auch kein sonstiges, in sich
                // abgeschlossenes Werkzeug in diesem Task (kein Datei-Schreiben, kein
                // Befehl gelaufen, kein merke_dir/web_search/erinnere_dich/... siehe
                // other_tool_used oben), Antwort behauptet aber offenbar eine erledigte
                // Aktion — rein technische Prüfung, kein Raten am Wortlaut. Ohne
                // other_tool_used feuerte das bei JEDER reinen Wissensfrage und bei
                // JEDER Recherche/Gedächtnis-Aufgabe, die korrekt nur lesende Werkzeuge
                // nutzte — live im Benchmark beobachtet (0.1.135, 10.07.2026), siehe
                // ipc-monitoring-zweck-Auswertung. Seit looks_like_mutation_request zählen
                // auch reine Lese-Werkzeuge (read_file, list_dir, ...) als Beleg, wenn die
                // Nutzeranfrage nicht nach einer Änderung klingt — sonst bekam z.B. eine
                // reine Analyseaufgabe ("Analysiere diese zwei Skripte") trotz zweier
                // read_file-Aufrufe einen Retry und lieferte die Antwort doppelt (live
                // beobachtet 2026-07-10, sichtbar seit dem round_start-UI-Fix in app.js).
                // Zusätzliche Ausnahme wie oben: eine echte Frage
                // (looks_like_pure_question) bestätigt keine Aktion, Retry wäre
                // sinnlos — live beobachtet 2026-07-10 bei "Wo waren wir zuletzt?".
                // Zusätzlich: files_touched allein reicht nicht als Beleg — ein
                // erfolgreicher write_file/edit_file-Aufruf, der den Dateiinhalt
                // gegenüber dem Stand vor diesem Task NICHT verändert hat, zählt
                // NICHT als echte Mutation (Vergleich gegen pre_edit_snapshots).
                // Live beobachtet 2026-07-10: Modell behauptete zweimal "fertig",
                // ohne je write_file aufzurufen — dieser Vergleich fängt zusätzlich
                // den saubereren, aber ebenso falschen Fall ab, dass ein Tool zwar
                // lief, aber inhaltlich nichts bewirkt hat.
                // (real_file_change/no_mutation_yet werden jetzt weiter oben berechnet,
                // vor dem pending_question-Zweig, der sie ebenfalls braucht.)
                // Bis zu MAX_NO_ACTION_RETRIES Versuche, jeder mit einem anderen Ansatz.
                if (no_mutation_yet || plan_unfinished)
                    && !is_empty
                    && retry_attempt < MAX_NO_ACTION_RETRIES
                    && !pure_question_or_ack_exempt
                {
                    // Siehe Kommentar im pending_question-Zweig oben: bei bereits
                    // angefasster, aber wirkungsloser Datei die spezifischere Reihe nutzen.
                    let instructions: &[&str; MAX_NO_ACTION_RETRIES] = if files_touched.is_empty()
                    {
                        &NO_ACTION_RETRY_INSTRUCTIONS
                    } else {
                        &NO_OP_EDIT_RETRY_INSTRUCTIONS
                    };
                    // Wie im pending_question-Zweig: echter assistant-Turn + echter
                    // neuer user-Turn statt System-Prompt-Anhang (siehe dortiger Kommentar
                    // und commit_user_nudge-Doku in history.rs).
                    self.history.commit_final_text(text.clone(), self.last_reasoning.take());
                    self.history.commit_user_nudge(with_recipe(
                        instructions[retry_attempt],
                        self.tool_recipe,
                    ));
                    retry_attempt += 1;
                    retry_streak += 1;
                    // UI-Signal: neue Runde beginnt (Antwort-Blase wird in app.js
                    // geleert statt angehäuft — Zwischenversuche bleiben unsichtbar).
                    let _ = self.tx.send(BackendMsg::RoundStart {
                        id: self.task_id.clone(),
                        reason: "no_tool_used".to_string(),
                        retry_streak,
                    });
                    continue;
                }

                // Alle Nudge-Versuche (egal ob durch pending_question oder diesen
                // Check ausgelöst) sind verbraucht, und IMMER NOCH keine echte
                // Mutation — das Modell hat alle unterschiedlichen Aufforderungen
                // ignoriert. Statt die (möglicherweise erfundene) Erfolgsmeldung
                // kommentarlos zu übernehmen, wird der Task ehrlich als nicht
                // verifizierbar gemeldet. Rein technische Prüfung (dieselbe
                // no_mutation_yet-Bedingung wie oben), kein zusätzliches
                // Wortlaut-Raten. Live beobachtet 2026-07-10: Modell behauptete
                // mehrfach "fertig", auch nach mehreren Aufforderungen.
                if no_mutation_yet
                    && !is_empty
                    && retry_attempt >= MAX_NO_ACTION_RETRIES
                    && !pure_question_or_ack_exempt
                {
                    let conv_text = match action_summary(&files_touched, &commands_run) {
                        Some(a) => format!("{RETRY_IGNORED_MESSAGE}\n\n{a}"),
                        None => RETRY_IGNORED_MESSAGE.to_string(),
                    };
                    self.finish_task(RETRY_IGNORED_MESSAGE.to_string(), &conv_text, true).await?;
                    return Ok(());
                }

                // Nach bereits getaner Arbeit greift der Schutz oben nicht mehr — jede
                // Textantwort beendete den Task, auch wenn sie nur weitere Schritte
                // ankündigt. Genau einmal nachfassen, statt es beim Ankündigen zu
                // belassen; bleibt es danach bei Text, gilt der Task als fertig.
                if !is_empty && post_action_nudges == 0 && !pure_question_or_ack_exempt {
                    post_action_nudges += 1;
                    self.history.commit_final_text(text.clone(), self.last_reasoning.take());
                    self.history.commit_user_nudge(POST_ACTION_NUDGE.to_string());
                    retry_streak += 1;
                    let _ = self.tx.send(BackendMsg::RoundStart {
                        id: self.task_id.clone(),
                        reason: "no_tool_used".to_string(),
                        retry_streak,
                    });
                    continue;
                }

                // Bei anhaltender Leere: ehrliche Meldung statt eines stillen "fertig".
                // Sonst gilt die Antwort des Modells unverändert als Ergebnis — der Runner
                // führt Werkzeuge aus und meldet echte Fehler zurück, er rät nicht am
                // Wortlaut, ob die KI "wirklich" fertig ist.
                let final_text = if is_empty {
                    // Diese Meldung ging bisher nur an die Oberfläche; im Verlauf landete
                    // der leere String, auf der Platte war also nichts, was den Fall von
                    // einem Abbruch unterscheidet. Jetzt steht er im Fehler-Protokoll.
                    self.client.log_error_event(
                        "Aufgabe mit leerer Modellantwort beendet",
                        serde_json::json!({
                            "finish_reason": response.finish_reason,
                            "dialekt_warnung": response.dialect_warning,
                            "prompt_tokens": response.usage.as_ref().map(|u| u.prompt_tokens),
                            "completion_tokens": response.usage.as_ref().map(|u| u.completion_tokens),
                            "cached_tokens": response.usage.as_ref().map(|u| u.cached_tokens()),
                        }),
                    );
                    EMPTY_STUCK_MESSAGE.to_string()
                } else {
                    text.clone()
                };
                // Das Aktions-Protokoll ergänzen, damit der nächste Task weiß, was getan wurde.
                // `final_text` statt `text`: bei einer leeren Antwort enthält `text` nichts,
                // der Verlauf bekam also einen leeren Turn — hinterher war er nicht von einem
                // Abbruch („Abgebrochen.") zu unterscheiden. Jetzt steht die Stuck-Meldung
                // auch im Verlauf.
                let conv_text = match action_summary(&files_touched, &commands_run) {
                    Some(a) if final_text.trim().is_empty() => a,
                    Some(a) => format!("{final_text}\n\n{a}"),
                    None => final_text.clone(),
                };
                self.finish_task(final_text, &conv_text, false).await?;
                return Ok(());
            }

            // ── Tool-Calls abarbeiten: genau EINER pro Runde ─────────────────────
            // Lokale Modelle produzieren in Folge-Calls derselben Runde oft Müll
            // (halbe Argumente, Wiederholungen). Der erste Call läuft; weitere werden
            // mit klarer Ansage zurückgestellt — das Modell wiederholt sie bei Bedarf
            // in der nächsten Runde mit frischem Zwischenstand.
            let mut executed_in_round = false;
            // Der Antworttext dieser Runde wird unten für den Plan-Nachzug gebraucht;
            // response.content muss daher vor der Tool-Schleife gegriffen werden.
            let antwort_text = response.content.clone().unwrap_or_default();
            let mut plan_in_dieser_runde = false;
            for tool_call in response.tool_calls {
                // LlmToolCall an alle IPC-Clients broadcasten (Live-Monitoring).
                let _ = self.tx.send(BackendMsg::LlmToolCall {
                    id: self.task_id.clone(),
                    tool: tool_call.function.name.clone(),
                    arguments: tool_call.function.arguments.to_string(),
                });
                // `.take()` hängt den Denktext nur an den ERSTEN assistant-Turn dieser
                // Runde — bei mehreren Calls in derselben Runde stünde derselbe
                // Gedankengang sonst mehrfach im Kontext.
                self.history
                    .commit_tool_call(tool_call.clone(), self.last_reasoning.take());

                if executed_in_round {
                    self.history.commit_tool_result(
                        &tool_call.id,
                        &tool_call.function.name,
                        "Zurückgestellt: nur ein Werkzeug-Aufruf pro Runde. Falls noch \
                        nötig, in der nächsten Antwort wiederholen."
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
                match tracker.register(fingerprint.clone(), last_result_ok, &last_result_content) {
                    action_tracker::RepeatCheck::Proceed => {}
                    // Zwei unterschiedliche Ursachen brauchen unterschiedliche Ratschläge:
                    // exakt derselbe Aufruf wiederholt braucht "wechsle den Ansatz", ein
                    // wiederkehrendes Fehler-Muster über verschiedene Aufrufe hinweg braucht
                    // "lies die Fehlermeldung genau, behebe die Ursache" — dieselbe generische
                    // Meldung für beide Fälle brachte nichts, wenn das Modell den Rat beim
                    // ersten Mal schon ignoriert hatte.
                    action_tracker::RepeatCheck::Nudge(reason) => {
                        warn!("Wiederholung erkannt ({reason:?}) — Ausführung blockiert, Modell wird angestupst");
                        let msg = match reason {
                            action_tracker::NudgeReason::IdenticalAction =>
                                "FEHLER: Exakt dieselbe Aktion mehrfach hintereinander ohne \
                                Fortschritt — NICHT ausgeführt. Nicht denselben Aufruf nochmal \
                                versuchen: anderen Pfad/Ansatz wählen oder endgültige Antwort \
                                geben.",
                            action_tracker::NudgeReason::SameError =>
                                "FEHLER: Verschiedene Versuche scheitern immer wieder am selben \
                                Fehler — NICHT ausgeführt. Fehlermeldung genau lesen und die \
                                eigentliche Ursache beheben, bevor du es erneut versuchst.",
                        };
                        self.history.commit_tool_result(
                            &tool_call.id,
                            &tool_call.function.name,
                            msg.to_string(),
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
                        self.finish_task(message, &conv_text, true).await?;
                        return Ok(());
                    }
                }

                // Inhalt VOR der Ausführung sichern — nur beim ersten Zugriff auf einen
                // Pfad in diesem Task, damit spätere Aufrufe auf denselben Pfad den
                // ursprünglichen (nicht den zwischenzeitlich geänderten) Stand behalten.
                if matches!(tool_call.function.name.as_str(), "write_file" | "edit_file") {
                    if let Some(p) = tool_call.function.arguments["path"].as_str() {
                        let p = p.trim().to_string();
                        if !p.is_empty() {
                            pre_edit_snapshots.entry(p.clone()).or_insert_with(|| {
                                crate::fs::path::resolve_workspace_path(&self.workspace, &p)
                                    .ok()
                                    .and_then(|full| std::fs::read_to_string(full).ok())
                            });
                        }
                    }
                }

                let result_content = match &validation {
                    Ok(_) => self.execute_tool(&tool_call).await,
                    Err(msg) => msg.clone(),
                };
                executed_in_round = true;
                if tool_call.function.name == "setze_plan" {
                    plan_in_dieser_runde = true;
                }
                // Erkennt einen Fehlschlag am Präfix — bewusst auch "ERROR:" (englisch)
                // zusätzlich zum üblichen "FEHLER:" akzeptiert, falls eine Fehlermeldung
                // (z.B. aus einer externen Bibliothek/einem Tool-Ergebnis) auf Englisch
                // zurückkommt. Live beobachtet 2026-07-12: eine vom Nutzer abgelehnte
                // Aktion (shell_tools.rs) fehlte hier das Präfix komplett und wurde
                // fälschlich als Erfolg gewertet (siehe dortiger Fix) — das hat sowohl
                // die Wiederholungserkennung als auch die Aktions-Protokollierung
                // getäuscht und dem Modell erlaubt, einen Erfolg zu behaupten, den es
                // nie gab.
                let ok = !(result_content.starts_with("FEHLER:")
                    || result_content.starts_with("ERROR:"));
                retry_streak = if ok { 0 } else { retry_streak + 1 };
                last_result_ok = ok;
                last_result_content = result_content.clone();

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
                    "merke_dir" | "erinnere_dich" | "web_search" | "read_url" | "click_link"
                    | "download_image" | "notify" | "klicke_element" | "schreibe_in_feld"
                    | "dbus_call" | "dbus_introspect" | "list_background" | "stop_background"
                    | "frage_nutzer" | "lies_anleitung"
                        if ok =>
                    {
                        other_tool_used = true;
                    }
                    // Reine Lese-Werkzeuge zählen nur dann als Beleg, wenn die
                    // ursprüngliche Nutzeranfrage nicht nach einer Änderung klingt
                    // (siehe looks_like_mutation_request) — sonst bliebe die Lücke
                    // offen, die dieser Check ursprünglich schließen sollte (Modell
                    // liest eine Datei mit Änderungsabsicht, schreibt sie aber nie).
                    "read_file" | "list_dir" | "search_files" | "search_in_files"
                    | "view_image" | "lies_fenster"
                        if ok && !self.is_mutation_request =>
                    {
                        other_tool_used = true;
                    }
                    _ => {}
                }

                let label = if ok {
                    tool_display_label(&tool_call.function.name, &tool_call.function.arguments)
                } else {
                    None
                };

                let result_content_for_scan = result_content.clone();

                let _ = self.tx.send(BackendMsg::ToolResult {
                    id: self.task_id.clone(),
                    ok,
                    tool: tool_call.function.name.clone(),
                    label,
                    retry_streak,
                    output: result_content.clone(),
                });

                self.history.commit_tool_result(
                    &tool_call.id,
                    &tool_call.function.name,
                    result_content,
                );

                // Laufende Fakten-Erfassung, Teil 2: jedes erfolgreiche
                // Tool-Ergebnis scannen. Läuft erst sichtbar an, sobald
                // watch_categories per assess_task() gesetzt wurde. Inline
                // statt gespawnt — derselbe KI-Aufruf wie assess_task/
                // assess_completion, kein separater Embedding-Roundtrip mehr.
                if self.is_task_instruction && ok {
                    let store = FactStore::load(&self.workspace);
                    if !store.watch_categories.is_empty() {
                        let goal_text = store.goal.clone().unwrap_or_default();
                        let found = scan_for_facts(
                            &self.client,
                            &goal_text,
                            &store.watch_categories,
                            &store.facts,
                            &result_content_for_scan,
                        )
                        .await;
                        if !found.is_empty() {
                            let mut store = FactStore::load(&self.workspace);
                            store.fuege_fakten_hinzu(found);
                            let _ = store.save(&self.workspace);
                        }
                    }
                }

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
                        "Werkzeug '{failing_tool}' scheiterte mehrfach. Pflichtfelder prüfen \
                        oder anderen Ansatz nehmen."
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
                    self.finish_task(message.clone(), &conv_text, true).await?;
                    return Ok(());
                }
            }

            // ── Plan-Nachzug: das Modell hat einen Schritt als fertig erklärt, ihn aber
            // nicht abgehakt. Rein mechanischer Abgleich mit dem gespeicherten Plan
            // („Schritt <N>" oder der Schritt-Text selbst), kein Raten am Wortlaut.
            // Live beobachtet 2026-11-22: neunstündiger Task, in dem jede Fertigstellung
            // ausgesprochen, der Plan aber nie nachgezogen wurde — current blieb auf 1
            // stehen und plan_unfinished oben schickte jede fertige Antwort zurück ins
            // Weitermachen. Eingriff wie die anderen Nudges: erst die eigene Antwort als
            // assistant-Turn, dann ein echter user-Turn (System-Anhänge werden nach
            // history.rs-Doku nachweislich ignoriert). Je Schritt genau einmal.
            if !plan_in_dieser_runde {
                if let Some(plan) = &self.current_plan {
                    if let Some(n) = plan.fertig_genannter_schritt(&antwort_text) {
                        if !self.plan_nachzug_erfolgt.contains(&n) {
                            self.plan_nachzug_erfolgt.push(n);
                            let gesamt = plan.steps().len();
                            let erwarteter = if n >= gesamt { gesamt + 1 } else { n + 1 };
                            self.history
                                .commit_user_nudge(format!(
                                    "Du hast Schritt {n} als fertig genannt, aber den Plan nicht                                      nachgezogen. Rufe JETZT setze_plan auf: dieselben Schritte als                                      Liste im Feld 'schritte' und aktueller_schritt={erwarteter}.                                      Ist alles erledigt, ist aktueller_schritt={gesamt_plus_1}.                                      Erst danach weiterarbeiten.",
                                    gesamt_plus_1 = gesamt + 1
                                ));
                            let _ = self.tx.send(BackendMsg::RoundStart {
                                id: self.task_id.clone(),
                                reason: "plan_nachzug".to_string(),
                                retry_streak,
                            });
                            continue;
                        }
                    }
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

        // Denktext-Callback: derselbe Live-Stream, nur als EIGENE Nachricht
        // (`BackendMsg::ReasoningDelta`) — die Oberfläche füllt damit die Denk-Leiste über
        // der Eingabe und nie die Antwort-Blase. Bewusst ein zweiter Closure statt eines
        // gemeinsamen: Antwort-Text und Denktext haben getrennte Wege, damit der Denktext
        // nirgends als Antworttext durchgeht.
        let tx_reasoning = self.tx.clone();
        let task_id_reasoning = self.task_id.clone();
        let on_reasoning = move |text: &str| {
            if text.is_empty() {
                return;
            }
            let _ = tx_reasoning.send(BackendMsg::ReasoningDelta {
                id: task_id_reasoning.clone(),
                text: text.to_string(),
            });
        };

        // Der aktuelle Planstand wird bei JEDER Anfrage mitgegeben (nicht in die
        // History committet) — so bleibt er im Blick, egal wie lang der Task wird.
        // AUSNAHME frischer Einspruch: da bleibt der Hinweis weg. Er würde das Modell
        // genau in den Schritt zurückdrücken, dessen Berechtigung der Nutzer gerade
        // infrage gestellt hat — gemessen am 16.12.2026: vier Einsprüche im Verlauf, und
        // danach 49 Runden stur weiter am alten Plan.
        // Ein evtl. gesetzter Werkzeug-Fehlschlag-Hinweis wird genauso angehängt statt
        // als gefälschte user-Nachricht committet, und danach sofort geleert (einmalig).
        let plan_reminder = if self.einspruch_frisch {
            None
        } else {
            self.current_plan.as_ref().map(|p| p.reminder())
        };
        let failure_note = self.pending_tool_failure_note.take();
        // Einmalig — gilt nur für die erste Runde des Tasks, danach geleert.
        let pending_question_note = self.pending_question_instruction.take();
        let previous_failure_note = self.pending_previous_failure_note.take();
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
        if let Some(p) = &previous_failure_note {
            instruction_parts.push(p.clone());
        }
        if let Some(p) = &plan_reminder {
            instruction_parts.push(p.clone());
        }
        if self.einspruch_frisch {
            // Dieselbe Runde, in der der Einspruch eingesetzt wurde: hier steht, was das
            // Modell jetzt tun soll, an der Stelle, an der sonst der Plan-Hinweis steht.
            instruction_parts.push(
                "Der Nutzer hat gerade Einspruch erhoben — seine letzte Nachricht ist der \
                 Einspruch. Beantworte ihn in dieser Runde, bevor du deinen Plan weiterschiebst: \
                 ein, zwei Sätze, was du daraus machst. Nachsehen (lesen, anzeigen, messen) ist \
                 erlaubt, ein Schritt deines bisherigen Plans ist es in dieser Runde nicht."
                    .to_string(),
            );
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
        // Enthält die zuletzt gestellte Nutzerfrage einen `[Bild: pfad]`-Marker (per
        // Anhängen-Button oder Drag&Drop erzeugt, electron/renderer/app.js), wird das
        // Bild NUR für die abgehenden Anfragen dieser Runde als echter multimodaler
        // Content-Block eingebettet — die History bleibt Text (siehe
        // chat_with_tools_and_image-Doku). Einmal pro Runde berechnet und für die
        // Retry-Versuche unten wiederverwendet, da sich die letzte Nutzer-Nachricht
        // zwischen den Versuchen nicht ändert.
        let image_override = messages
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .and_then(|m| m.content.as_deref())
            .and_then(|text| crate::api::vision::build_inline_image_content(&self.workspace, text));
        // Ein FLUX-Lauf, der den Text-Server für die Bildrechnung herunterfährt, wird hier
        // abgewartet — sonst geht diese Anfrage an einen Server, der gerade absichtlich
        // nicht antwortet (siehe `flux_warten`).
        self.warten_auf_flux_lauf().await;
        let result = self
            .client
            .chat_with_tools_and_image(messages, tools.to_vec(), None, Some(&on_token), Some(&on_reasoning), image_override.clone())
            .await;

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
                // Bisher nur im Server-Log: im Debug-Protokoll war von einer Kürzung und
                // erst recht vom Aufgeben nach wirkungsloser Kürzung nichts zu sehen.
                self.client.log_error_event(
                    "Kontext-Überlauf — gekürzt und erneut angefragt",
                    serde_json::json!({
                        "nachrichten": self.history.len(),
                        "fehler": e.to_string(),
                    }),
                );
                let freed = self.history.compact_for_overflow(8000);
                if freed == 0 {
                    self.client.log_error_event(
                        "Kontext-Überlauf — Kürzung brachte nichts, Aufgabe gibt auf",
                        serde_json::json!({
                            "nachrichten": self.history.len(),
                            "fehler": e.to_string(),
                        }),
                    );
                    return Err(e);
                }
                let messages = self.history.request_messages(combined_instruction.as_deref());
                self.client
                    .chat_with_tools_and_image(messages, tools.to_vec(), None, Some(&on_token), Some(&on_reasoning), image_override.clone())
                    .await?
            }
        };

        let empty_content = response.content.as_deref().map_or(true, |c| c.trim().is_empty());
        // `cancelled()` hier, nicht erst in der Schleife oben: ein abgebrochener Task bringt
        // eine halbe (oder leere) Modellantwort mit — die wie eine echte Leere zu behandeln
        // und identisch neu anzufragen, würde nach dem Abbruch noch eine Anfrage rausjagen.
        if empty_content && response.tool_calls.is_empty() && !self.cancelled() {
            self.client.dump_invalid_response(&format!(
                "leere Modellantwort: kein Text, keine Tool-Calls, finish_reason={:?}",
                response.finish_reason
            ));

            // Leiter statt eines einzigen identischen Wurfs. Gemessen am 15.12.2026 an je
            // fünfzehn Würfen auf derselben warmen Anfrage: die **identische** Anfrage kam
            // 8 von 15 Mal wieder leer zurück, `medium` 0 von 15, `high` 1 von 15, `off`
            // 0 von 15. Der Grund ist der Prompt-Cache der Engine — die identische Anfrage
            // läuft immer auf denselben Cache-Eintrag und damit in dieselbe Antwort, die nur
            // Denktext hervorbringt und mit `stop` endet. Eine andere Denk-Stufe ändert das
            // Chat-Template, trifft einen anderen Eintrag und antwortet. Die eingestellte
            // Stufe des Clients wird dabei nie geändert: die Überscheidung gilt genau für
            // die eine Anfrage, jede folgende Runde läuft wieder auf der gewohnten Stufe.
            let stufen = eskalations_stufen(&self.client.reasoning_effort());
            let mut durchgelaufene_stufen = Vec::new();
            for stufe in stufen {
                if self.cancelled() {
                    break;
                }
                warn!("Leere Modellantwort — Neuversuch mit Denk-Stufe '{stufe}'");
                durchgelaufene_stufen.push(stufe.to_string());
                self.client.set_stufe_fuer_naechste_anfrage(stufe);
                let retry_messages = self.history.request_messages(combined_instruction.as_deref());
                // Vorher verschluckte `if let Ok(...)` jeden Fehler des Neuversuchs und
                // reichte die leere Originalantwort durch — ohne eine einzige
                // Protokollzeile. Live gesehen am 2026-12-10 (12:32:26): leere Antwort, kein
                // Neuversuch im Protokoll, im Verlauf ein leerer Turn. Jeder Ausgang wird
                // jetzt festgehalten; vom Denktext des Neuversuchs steht nur die
                // Zeichenzahl auf der Platte, nie der Text selbst.
                match self
                    .client
                    .chat_with_tools_and_image(retry_messages, tools.to_vec(), None, Some(&on_token), Some(&on_reasoning), image_override.clone())
                    .await
                {
                    Ok(retry_response) => {
                        let leer = retry_response
                            .content
                            .as_deref()
                            .map_or(true, |c| c.trim().is_empty())
                            && retry_response.tool_calls.is_empty();
                        self.client.log_error_event(
                            if leer {
                                "leere Modellantwort: Neuversuch erneut leer"
                            } else {
                                "leere Modellantwort: Neuversuch mit anderer Denk-Stufe gerettet"
                            },
                            serde_json::json!({
                                "denk_stufe": stufe,
                                "finish_reason": retry_response.finish_reason,
                                "denkzeichen": retry_response
                                    .reasoning
                                    .as_ref()
                                    .map(|r| r.chars().count()),
                                "prompt_tokens": retry_response
                                    .usage
                                    .as_ref()
                                    .map(|u| u.prompt_tokens),
                                "cached_tokens": retry_response
                                    .usage
                                    .as_ref()
                                    .map(|u| u.cached_tokens()),
                            }),
                        );
                        if !leer {
                            return Ok(retry_response);
                        }
                    }
                    Err(error) => {
                        self.client.log_error_event(
                            "leere Modellantwort: Neuversuch fehlgeschlagen",
                            serde_json::json!({
                                "denk_stufe": stufe,
                                "fehler": error.to_string(),
                            }),
                        );
                    }
                }
            }
            self.client.log_error_event(
                "leere Modellantwort: alle Neuversuche durch, Antwort bleibt leer",
                serde_json::json!({
                    "durchprobte_stufen": durchgelaufene_stufen,
                    "ausgangs_stufe": self.client.reasoning_effort(),
                    "finish_reason_der_leeren_antwort": response.finish_reason,
                }),
            );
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
            "setze_plan" => {
                // Rückt der Plan einen Schritt weiter, ist ein Arbeitsabschnitt fertig —
                // der richtige Moment, den Stand fortzuschreiben, statt bis zur nächsten
                // Verdichtung zu warten (die bei kurzem Verlauf nie kommt).
                let vorher = self.current_plan.as_ref().map(plan::TaskPlan::current);
                let gesamt = self
                    .current_plan
                    .as_ref()
                    .map(|p| p.steps().len())
                    .unwrap_or(0);
                let (out, abgehakt) = self.execute_setze_plan(args, vorher);
                let nachher = self.current_plan.as_ref().map(plan::TaskPlan::current);
                // Nur ein vorwärts gerückter Plan ist ein fertiger Schritt; ein zurück
                // gesetzter Zähler soll dem Nutzer keinen Erfolg melden.
                let weiter = matches!((vorher, nachher), (Some(v), Some(n)) if n > v)
                    || matches!((vorher, nachher), (Some(_), None));
                if vorher.is_some() && nachher != vorher && !abgehakt.is_empty() {
                    let stand = self.refresh_state_summary().await;
                    if weiter {
                        let naechster_text = self
                            .current_plan
                            .as_ref()
                            .and_then(|p| p.steps().get(p.current().saturating_sub(1)).cloned());
                        // Ein Sprung des Zählers hat mehrere Schritte auf einmal abgehakt —
                        // gemeldet wird die ganze Spanne und nicht nur der Schritt am alten
                        // Zähler. Sonst steht im Fenster „Schritt 5/8 erledigt" direkt über
                        // „Plan fertig", und die Schritte dahinter sind für den Nutzer
                        // spurlos verschwunden (live gesehen 15.12.2026).
                        // Leere `abgehakt` heißt: der Aufruf hat eine ANDERE Schrittliste
                        // gesetzt — ein neues Setzen, kein Abhaken. Dazu dem Nutzer einen
                        // fertigen Schritt des alten Plans zu melden wäre falsch.
                        let texte: Vec<String> =
                            abgehakt.iter().map(|(_, text)| text.clone()).collect();
                        let erste = abgehakt
                            .first()
                            .map(|(n, _)| *n)
                            .unwrap_or_else(|| vorher.unwrap_or(1));
                        let letzte = abgehakt.last().map(|(n, _)| *n).unwrap_or(erste);
                        let _ = self.tx.send(BackendMsg::ProgressNote {
                            id: self.task_id.clone(),
                            done_step: erste,
                            done_step_bis: letzte,
                            done_text: texte.first().cloned().unwrap_or_default(),
                            done_texts: texte,
                            total_steps: gesamt,
                            next_text: naechster_text,
                            state: stand.unwrap_or_default(),
                        });
                    }
                }
                out
            }
            "merke_dir" => self.execute_merke_dir(args).await,
            "erinnere_dich" => self.execute_erinnere_dich(args),
            "lies_anleitung" => self.execute_lies_anleitung(args),
            "lies_fenster" => self.execute_lies_fenster(args),
            "klicke_element" => self.execute_klicke_element(args),
            "schreibe_in_feld" => self.execute_schreibe_in_feld(args),
            "frage_nutzer" => self.execute_frage_nutzer(args).await,
            "interaktiver_befehl" => self.execute_interactive_terminal(args).await,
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

/// Entfernt einen optionalen Markdown-Codeblock-Zaun (```json ... ``` bzw. ``` ... ```)
/// um eine LLM-Antwort, bevor sie als JSON geparst wird — lokale Modelle halten sich
/// trotz expliziter Anweisung nicht immer an "kein Markdown".
fn strip_json_fence(s: &str) -> &str {
    let s = s.trim();
    let s = s.strip_prefix("```json").or_else(|| s.strip_prefix("```")).unwrap_or(s);
    s.strip_suffix("```").unwrap_or(s).trim()
}

/// Parst eine Fakten-Abgleich-Antwort in einen `FactStore`. `None` bei kaputtem
/// JSON oder fehlender Struktur — der Aufrufer behandelt das als best-effort-Fehlschlag.
/// `watch_categories` und `was_cancelled` kommen NICHT aus der KI-Antwort (die
/// kennt nur goal/facts), sondern werden vom bestehenden Store übernommen,
/// damit der Fakten-Abgleich sie nicht versehentlich löscht.
fn parse_fact_store_json(
    raw: &str,
    watch_categories: Vec<String>,
    was_cancelled: bool,
) -> Option<FactStore> {
    #[derive(serde::Deserialize)]
    struct Parsed {
        goal: Option<String>,
        #[serde(default)]
        facts: Vec<Fact>,
    }

    let cleaned = strip_json_fence(raw);
    let parsed: Parsed = serde_json::from_str(cleaned).ok()?;
    Some(FactStore {
        goal: parsed.goal,
        watch_categories,
        facts: parsed.facts,
        was_cancelled,
    })
}

/// Laufende, KI-gestützte Fakten-Prüfung nach jeder Ein-/Ausgabe einer laufenden
/// Aufgabe. Ersetzt die frühere embedding-basierte Fassung (siehe Design-Spec
/// Abschnitt E, Verlaufs-Notiz 2026-07-13): ein dedizierter Embedding-Server ist
/// Spezial-Hardware, die sich nicht jeder Nutzer leisten kann/will — dieser
/// Aufruf nutzt stattdessen dasselbe, ohnehin konfigurierte Chat-Modell wie
/// `assess_task`/`assess_completion`. Bewusst EIN KI-Aufruf pro Aufruf statt nur
/// ein billiger Vorfilter (expliziter Nutzerwunsch: Kosten egal, Vollständigkeit
/// vor Sparsamkeit). Freie Funktion (nicht Methode), weil sie auch aus
/// `Runner::new` heraus aufgerufen wird, bevor `Self` existiert.
async fn scan_for_facts(
    client: &LlmClient,
    goal: &str,
    watch_categories: &[String],
    existing_facts: &[Fact],
    text: &str,
) -> Vec<Fact> {
    if watch_categories.is_empty() || text.trim().is_empty() {
        return Vec::new();
    }
    let categories_json = serde_json::to_string(watch_categories).unwrap_or_default();
    // Bereits bekannte Fakten mit in den Prompt geben, damit die KI Dopplungen
    // (auch in anderer Formulierung) selbst erkennt. Live beobachtet
    // (SVP-Diagnose-Session, 2026-07-14): ohne das wuchs facts.json mit
    // zunehmend redundanten Einträgen zum selben Sachverhalt (z.B. dieselbe
    // GPU-Compute-Capability vier Mal in leicht anderer Formulierung) — das
    // hat den System-Prompt unnötig aufgebläht.
    let known_json = serde_json::to_string(existing_facts).unwrap_or_default();
    let prompt = format!(
        "Ziel: {goal}\n\n\
        Wichtige Kategorien für diese Aufgabe (JSON): {categories_json}\n\n\
        Bereits bekannte Fakten (JSON) — NICHT erneut nennen, auch nicht in \
        anderer Formulierung: {known_json}\n\n\
        Neuer Text:\n{text}\n\n\
        Enthält dieser Text einen klaren, aufgabenrelevanten, NEUEN Fakt zu \
        einer dieser Kategorien (z.B. eine konkrete Versionsnummer, ein \
        Befehl, eine Kompatibilitäts-Einschränkung, ein Preis, ein Fehler), \
        der noch NICHT in den bereits bekannten Fakten steht? Das gilt \
        ausdrücklich auch für Befunde über DIESES System (z.B. \"Paket X ist \
        in Version Y installiert\", \"Programm Z fehlt\", \"Konfiguration \
        liegt unter /pfad\", \"Fenster heißt ...\") und für abgeschlossene \
        Schritte mit ihrem Ergebnis (z.B. \"X installiert und mit `befehl` \
        bestätigt\") — solche Befunde stammen meist aus Befehlsausgaben, \
        nicht aus Fließtext. Nur wirklich \
        wichtige, konkrete, neue Fakten nennen — keine Wiederholungen, keine \
        allgemeinen Aussagen. Antworte NUR als JSON-Array, leer wenn nichts \
        Neues zutrifft: [{{\"category\": \"...\", \"text\": \"...\"}}]"
    );
    let messages = vec![
        WireMessage::text(
            "system",
            "Du filterst laufend wichtige, konkrete, NEUE Fakten aus einem Gesprächsverlauf.",
        ),
        WireMessage::text("user", prompt),
    ];
    let raw = match client.chat_nebenanruf(messages).await {
        Ok(resp) => resp.content.unwrap_or_default(),
        Err(e) => {
            warn!("Laufende Fakten-Prüfung fehlgeschlagen: {e}");
            return Vec::new();
        }
    };
    let cleaned = strip_json_fence(&raw);
    let found: Vec<Fact> = serde_json::from_str(cleaned).unwrap_or_default();
    // Zusätzliches, günstiges Sicherheitsnetz gegen exakte Wiederholungen,
    // falls die KI die Anweisung trotzdem ignoriert.
    found
        .into_iter()
        .filter(|f| {
            !existing_facts
                .iter()
                .any(|e| e.text.trim().eq_ignore_ascii_case(f.text.trim()))
        })
        .collect()
}

/// Legt fest, welche Art von Information für eine Aufgabe wichtig ist
/// (`watch_categories`, Referenz für `scan_for_facts`). Läuft SOFORT bei
/// Aufgaben-Erkennung in `Runner::new`, NICHT erst beim ersten
/// `setze_plan`/`frage_nutzer` — live beobachtet (SVP-Beispiel, 2026-07-13,
/// zweiter Durchlauf mit KI-Scanner): Horst ruft diese Werkzeuge nicht
/// zuverlässig auf (handelt manchmal direkt durch, ohne zu fragen), das
/// System-Prompt-Signal aus Task 4 wird nicht immer befolgt. Ein Anker, der
/// von genau diesem unzuverlässigen Modellverhalten abhängt, ist ungeeignet —
/// deshalb jetzt unabhängig davon, direkt bei der Ziel-Erkennung. Freie
/// Funktion aus demselben Grund wie `scan_for_facts`: `Self` existiert in
/// `Runner::new` noch nicht.
async fn assess_task(client: &LlmClient, goal: &str) -> Option<Vec<String>> {
    let prompt = format!(
        "Aufgabe: {goal}\n\n\
        Welche Arten von Informationen sind für diese Aufgabe wichtig und \
        sollten festgehalten werden, wenn sie im weiteren Verlauf auftauchen \
        (z.B. \"Paketname und ob eine echte Alternative existiert\", \
        \"Versionsangaben\", \"Fehlermeldungen und ihre Ursache\")? \
        Antworte NUR als JSON-Array von kurzen Kategorie-Beschreibungen, \
        z.B. [\"...\", \"...\"]. Maximal 6 Kategorien."
    );
    let messages = vec![
        WireMessage::text(
            "system",
            "Du analysierst Aufgabenstellungen und legst fest, welche Art von \
            Zwischenergebnissen später wichtig sein wird.",
        ),
        WireMessage::text("user", prompt),
    ];
    let raw = match client.chat_nebenanruf(messages).await {
        Ok(resp) => resp.content.unwrap_or_default(),
        Err(e) => {
            warn!("Aufgaben-Einschätzung fehlgeschlagen: {e}");
            return None;
        }
    };
    let cleaned = strip_json_fence(&raw);
    let mut categories = serde_json::from_str::<Vec<String>>(cleaned).ok()?;

    // Zwei themenunabhängige Kategorien immer anhängen. Die KI leitet aus der
    // Aufgabe nur Sach-Kategorien ab (bei "SVP installieren" z.B. Versionen,
    // Paketquellen) — nichts davon passt auf das, was Shell-Befehle über DIESEN
    // Rechner herausfinden oder auf bereits Erledigtes. Der Scanner bekommt
    // Tool-Ergebnisse zwar zu sehen, verwarf sie aber mangels passender
    // Schublade: im SVP-Praxistest (20.07.2026) stammten alle 32 gesammelten
    // Fakten aus Webseiten, kein einziger vom System — obwohl dutzendfach
    // lokal geprüft wurde. Dadurch stellte Horst dreimal fest, dass mpv kein
    // VapourSynth hat, und "vergaß" es jedes Mal wieder.
    for fixed in [
        "Lokal geprüfter Systemzustand (installierte Versionen, Pfade, \
         vorhandene/fehlende Komponenten auf DIESEM Rechner)",
        "Erledigte Schritte und ihr konkretes Ergebnis",
    ] {
        if !categories.iter().any(|c| c == fixed) {
            categories.push(fixed.to_string());
        }
    }
    Some(categories)
}

/// Sonderbehandlung für eine Nutzernachricht direkt nach einem manuellen
/// Abbruch (siehe `FactStore::was_cancelled`-Doku). Fragt die KI mit fest
/// vorgegebenen Antwortoptionen statt freier Bewertung — genau dieser Fall
/// (kurze/mehrdeutige Statusmeldung nach einem Abbruch) ließ sich über die
/// üblichen billigen Klassifikatoren nicht zuverlässig einordnen (live
/// beobachtet, SVP-Beispiel 2026-07-13).
async fn classify_after_cancellation(
    client: &LlmClient,
    existing: FactStore,
    new_message: &str,
) -> FactStore {
    let old_goal = existing.goal.clone().unwrap_or_default();
    let prompt = format!(
        "Der Nutzer hat die vorige Aufgabe (\"{old_goal}\") abgebrochen und \
        schreibt jetzt: \"{new_message}\"\n\n\
        Was will er damit sagen?\n\
        A) Setzt dieselbe Aufgabe fort.\n\
        B) Die Aufgabe/das Problem ist bereits gelöst.\n\
        C) Eine komplett neue, andere Aufgabe.\n\n\
        Antworte NUR mit dem Buchstaben A, B oder C."
    );
    let messages = vec![
        WireMessage::text(
            "system",
            "Du ordnest eine Nutzernachricht nach einem Abbruch präzise einer \
            von drei vorgegebenen Kategorien zu.",
        ),
        WireMessage::text("user", prompt),
    ];
    let answer = match client.chat_nebenanruf(messages).await {
        Ok(resp) => resp.content.unwrap_or_default(),
        Err(e) => {
            warn!("Abbruch-Einordnung fehlgeschlagen: {e}");
            String::new()
        }
    };
    let letter = answer.trim().chars().find(|c| matches!(c, 'A' | 'B' | 'C'));

    match letter {
        Some('B') => FactStore::clear(),
        Some('C') => {
            let mut fresh = FactStore::reset_for_task(new_message.to_string());
            if let Some(categories) = assess_task(client, new_message).await {
                fresh.watch_categories = categories;
            }
            fresh
        }
        // 'A' oder unklare/fehlgeschlagene Antwort: als Fortsetzung behandeln
        // — sicherste Variante, kein Datenverlust.
        _ => {
            let mut kept = existing;
            kept.was_cancelled = false;
            kept
        }
    }
}
