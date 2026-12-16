use anyhow::{anyhow, Result};
use reqwest::Client;
use serde_json::json;
use std::io::IsTerminal;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};
use tracing::info;

use crate::api::request_debug::RequestDebugLogger;
use crate::api::types::{
    FunctionCall, ModelResponse, StreamChunk, ToolCall, ToolDefinition, UsageInfo, WireMessage,
};
use crate::net::NetworkPolicy;

/// Modelle, die komplett gesperrt sind — nie verwenden, auch nicht über Free-Accounts.
/// Sie sind unzuverlässig (429, leere Antworten, Disconnects) und verschleudern API-Guthaben.
const BLACKLISTED_MODELS: &[&str] = &[
    "google/gemma-4-31b-it:free",
    "google/gemini-4-26b-a4b-it:free",
    "qwen/qwen3-next-80b-a3b-instruct:free",
    "meta-llama/llama-3.3-70b-instruct:free",
    "qwen/qwen3-coder:free",
];

/// Wie viel Denk-Text pro Runde höchstens behalten wird (Ende, nicht Anfang — die
/// Entscheidung steht am Schluss eines Gedankengangs).
pub const REASONING_KEEP_CHARS: usize = 4000;

/// Prüft, ob ein Modellname auf der Blacklist steht.
fn is_blacklisted(model: &str) -> bool {
    BLACKLISTED_MODELS.iter().any(|b| model == *b)
}

/// Wiederholungserkennung für einen Stream: bricht die Runde ab, wenn ein kurzer
/// Textabschnitt (N-Gramm) innerhalb eines rollierenden Fensters mehrfach wortwörtlich
/// wiederkehrt — Anzeichen einer festhängenden Generierung. Live beobachtet: eine
/// einzelne Antwort lief 11.000+ Tokens lang in einer Wiederholungsschleife
/// (variierender Satzbau, aber wiederkehrende Kernphrasen), ohne dass je ein
/// finish_reason ankam (2026-07-12). N-Gramm-Zählung statt reinem Suffix-Vergleich,
/// weil sich der Wortlaut zwischen Wiederholungen leicht unterscheiden kann (in Python
/// gegen den echten Fall getestet). Bewusst KEIN reines Token-/Zeit-Limit, damit
/// legitime lange Antworten (z.B. große Dateien) nicht abgeschnitten werden —
/// `window` bleibt fensterbegrenzt, damit der Check bei solchen Antworten trotzdem
/// O(1) bleibt.
///
/// Zuständig seit 0.1.246 nur noch für den **Antwort**text. Der Zähler selbst taugt auch
/// für den Denktext — nur diese Maße taugen dort nicht (siehe `ReasoningLoopWatch` unten).
fn repeat_loop_hit(window: &mut String, text: &str) -> bool {
    const REPEAT_NGRAM_CHARS: usize = 20;
    const REPEAT_WINDOW_CHARS: usize = 500;
    const REPEAT_MIN_HITS: usize = 4;

    window.push_str(text);
    let window_len = window.chars().count();
    if window_len > REPEAT_WINDOW_CHARS {
        *window = window.chars().skip(window_len - REPEAT_WINDOW_CHARS).collect();
    }
    if window_len < REPEAT_WINDOW_CHARS {
        return false;
    }

    let window_chars: Vec<char> = window.chars().collect();
    ngram_wiederholung(&window_chars, REPEAT_NGRAM_CHARS, REPEAT_MIN_HITS)
}

/// Zählt N-Gramme im Fenster und meldet, ob eines `min_hits`-mal vorkommt.
/// `window` muss mindestens `ngram` Zeichen lang sein.
fn ngram_wiederholung(window: &[char], ngram: usize, min_hits: usize) -> bool {
    let mut counts: std::collections::HashMap<&[char], usize> =
        std::collections::HashMap::new();
    for start in 0..=(window.len() - ngram) {
        let gram = &window[start..start + ngram];
        let count = counts.entry(gram).or_insert(0);
        *count += 1;
        if *count >= min_hits {
            return true;
        }
    }
    false
}

/// Wiederholungserkennung für den **Denk**text — eigener Wächter, weil die Maße der
/// Antwort-Prüfung dort nachweislich falsch anschlagen.
///
/// Live belegt 2026-10-28 (Doom-Klon, lokales qwen3): `repeat_loop_hit` traf im Denktext
/// den Redewendungs-Fetzen " in Zeile 15, Spalte" viermal innerhalb von 500 Zeichen und
/// würgte die Runde kurz vor dem Tool-Call ab — dieselbe Anfrage lieferte direkt danach
/// `edit_file` und eine richtige Antwort. Übrig blieb eine Modellantwort ohne Text und
/// ohne Tool-Call, im Fenster: "Meine letzte Antwort kam leer zurück".
///
/// Der Test selbst ist derselbe N-Gramm-Zähler wie beim Antworttext — nur andere Maße.
/// Die Maße sind durchgemessen, nicht geschätzt (Wegwerfprogramm außerhalb vom Repo,
/// Fütterung in Häppchen wie im echten Stream) an elf Textformen: vier echte
/// Schleifenformen (wortgleich / Worttausch pro Zyklus / mit Versatz / nur kurze Fetzen)
/// und sieben legitime Denkformen (Gitterkoordinaten-Prosa, Zeilen-Aufzählung,
/// Leveltabelle, freier Fließtext, Muster mit steigenden Zahlen, Prosa mit Zitaten,
/// Prosa, die denselben Code-Ausschnitt im Wortlaut wieder aufgreift).
///
///   - Alle vier Schleifen treffen bis Gram 600 hinauf. Ein großer Gram ist hier nicht zu
///     groß, weil eine Denk-Schleife den ganzen Zyklus wiederholt, nicht nur einen Fetzen
///     daraus — und der Zyklus ist länger als 600 Zeichen.
///   - Alle sieben legitimen Formen bleiben ruhig. Gram 120 fiel trotzdem durch: Denkprosa,
///     die denselben 65-Zeichen-Code-Ausschnitt dreißig Mal zitiert, hat darin ein
///     120-Zeichen-Abschnitt viermal stehen. Ab 160 nicht mehr.
///   - Kleinere Fenster (1.200, 2.400) lassen dagegen die Gitterkoordinaten-Prosa nicht
///     durch: bei wenig Text im Fenster reicht ein Zufallstreffer.
///
/// Das Fenster muss erst voll sein, bevor überhaupt geprüft wird — eine Schleife kann
/// frühestens bei 4.000 Denk-Zeichen (grob 1.000 Tokens) gestoppt werden. Das ist der
/// eigentliche Unterschied zum alten Verhalten: dort stand der Abbruch bei 500 Zeichen,
/// mitten in einer Antwort, die gerade gut wurde.
#[derive(Default)]
struct ReasoningLoopWatch {
    /// Rollierendes Fenster des Denktextes.
    window: String,
    /// Zeichen im Fenster — wird mitgezählt, damit nicht bei jedem Häppchen neu ausgezählt
    /// werden muss.
    laenge: usize,
    /// Seit der letzten Prüfung hinzugekommene Zeichen.
    seit_pruefung: usize,
}

/// Länge der zu zählenden Abschnitte, achtmal so lang wie beim Antworttext (20): im
/// Denktext kommen kurze Abschnitte ständig wieder vor — " in Zeile 15, Spalte",
/// Dateinamen, "Feld 7: Wand" — und vier Treffer davon sind in 500 Zeichen normal.
const REASONING_REPEAT_NGRAM_CHARS: usize = 160;
/// Rollierendes Denk-Fenster, deutlich größer als das Antwort-Fenster (500): die falschen
/// Treffer kamen alle in den ersten 500 Denk-Zeichen. Volles Fenster heißt hier erst, dass
/// vier identische 160-Zeichen-Abschnitte über 4.000 Zeichen verteilt wirklich vorkommen.
const REASONING_REPEAT_WINDOW_CHARS: usize = 4_000;
const REASONING_REPEAT_MIN_HITS: usize = 4;
/// Die Prüfung läuft nicht bei jedem Häppchen, sondern alle so viele neue Zeichen.
const REASONING_REPEAT_CHECK_CHARS: usize = 200;

impl ReasoningLoopWatch {
    /// Denk-Häppchen anfüttern. True, sobald ein Abschnitt im Fenster oft genug vorkommt.
    ///
    /// Kosten (gemessen, längster nicht-treffender Fall): ~0,3 s für 23.000 Denk-Zeichen,
    /// verteilt über den Stream — der Stream selbst dauert um ein Vielfaches länger.
    fn push(&mut self, text: &str) -> bool {
        let added = text.chars().count();
        if added == 0 {
            return false;
        }
        self.window.push_str(text);
        self.laenge += added;
        if self.laenge > REASONING_REPEAT_WINDOW_CHARS {
            self.window = self
                .window
                .chars()
                .skip(self.laenge - REASONING_REPEAT_WINDOW_CHARS)
                .collect();
            self.laenge = REASONING_REPEAT_WINDOW_CHARS;
        }
        self.seit_pruefung += added;
        if self.laenge < REASONING_REPEAT_WINDOW_CHARS
            || self.seit_pruefung < REASONING_REPEAT_CHECK_CHARS
        {
            return false;
        }
        self.seit_pruefung = 0;
        let window_chars: Vec<char> = self.window.chars().collect();
        ngram_wiederholung(
            &window_chars,
            REASONING_REPEAT_NGRAM_CHARS,
            REASONING_REPEAT_MIN_HITS,
        )
    }
}

/// UI-Wert oder config.json auf eine der vier Stufen bringen: off / low / medium / high.
/// Was nicht erkannt wird, bleibt auf `default` — eine kaputte Config schaltet
/// Denken nicht still aus.
pub fn normalize_reasoning_effort(value: &str, default: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => "off".to_string(),
        "low" | "medium" | "high" => value.trim().to_ascii_lowercase(),
        // OpenRouter- und Template-Namen für dieselben Stufen.
        "minimal" => "low".to_string(),
        "xhigh" | "extra" | "on" | "auto" => "high".to_string(),
        _ => default.to_string(),
    }
}

/// Die Denk-Stufe, die gerade gelten soll — eine Zelle für den ganzen Prozess, weil die
/// Oberfläche sie umstellt und ein **laufender** Task sie bei seiner nächsten Anfrage
/// abnehmen muss. Bislang bekam der Client die Stufe einmal beim Task-Start und behielt
/// sie: ein Wechsel mitten in der Aufgabe verpuffte (vom Nutzer am 16.12.2026 bemerkt —
/// auf `low` umgestellt, die Aufgabe lief weiter auf `high`).
static STUFE_LIVE: std::sync::OnceLock<std::sync::Mutex<String>> = std::sync::OnceLock::new();

fn stufe_zelle() -> &'static std::sync::Mutex<String> {
    STUFE_LIVE.get_or_init(|| std::sync::Mutex::new("medium".to_string()))
}

/// Die gerade geltende Denk-Stufe ablesen (`off` / `low` / `medium` / `high`).
pub fn aktuelle_stufe() -> String {
    stufe_zelle()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Die Denk-Stufe für alle künftigen Anfragen festlegen — ausdrücklich auch mitten in
/// einer laufenden Aufgabe.
pub fn setze_stufe_live(stufe: &str) {
    *stufe_zelle().lock().unwrap_or_else(|e| e.into_inner()) = stufe.to_string();
}

/// Stufe für Nebenaufrufe des Ablaufs (siehe `chat_nebenanruf`): `off` ist der
/// Aus-Schalter, den sowohl Strata/llama.cpp (`reasoning_effort: "none"` plus
/// `enable_thinking: false`) als auch OpenRouter verstehen.
const NEBENAUFRUF_STUFE: &str = "off";

/// Die Denk-Stufe in die Request-Form bringen, die der jeweilige Server versteht:
/// - lokal (llama.cpp/Strata): `reasoning_effort` — "none" ist dort der Aus-Schalter,
///   zusätzlich `enable_thinking: false`, weil Hybrid-Templates (Qwen3) darüber steuern.
/// - OpenRouter: `reasoning`-Objekt mit `effort`. `exclude: true` bleibt in jeder
///   Stufe — es ist live verifiziert (2026-07-02), hält den Denktext aus der Antwort
///   heraus und verhindert, dass Modelle ihren Text ins Reasoning-Feld schreiben.
///   Kehrseite, bewusst hingenommen: `exclude: true` liefert den Denktext auch nicht
///   an Horst zurück (Doku: "the model will still use reasoning, but it won't be
///   returned in the response") — die Denk-Leiste der Oberfläche füllt sich bei
///   OpenRouter deshalb nicht. Sie füllt sich bei lokalen Servern (llama.cpp/Strata),
///   wo der Denktext ohnehin am meisten bringt. Umzustellen wäre ein Request-Form-
///   Experiment mit bekannter früherer Fehlerquelle (400 "Reasoning is mandatory",
///   404 "No endpoints found" — siehe Kommentar weiter unten).
pub fn apply_reasoning(request: &mut serde_json::Value, api_url: &str, effort: &str) {
    if api_url.contains("openrouter.ai") {
        let mut reasoning = json!({ "exclude": true });
        if effort != "off" {
            reasoning["effort"] = json!(effort);
        }
        request["reasoning"] = reasoning;
    } else if effort == "off" {
        request["chat_template_kwargs"] = json!({ "enable_thinking": false });
        request["reasoning_effort"] = json!("none");
    } else {
        request["reasoning_effort"] = json!(effort);
    }
}

pub struct LlmClient {
    client: Client,
    api_url: String,
    api_key: Option<String>,
    model: Option<String>,
    temperature: Option<f32>,
    top_p: f32,
    top_k: u32,
    /// Abweichende Denk-Stufe für die **nächste** eine Anfrage — die Leiter bei leerer
    /// Modellantwort (siehe `eskalations_stufen` im Runner). Am Anfang von
    /// `chat_with_tools_and_image` genommen, kann also weder in eine zweite Anfrage
    /// hinüberlaufen noch die eingestellte Stufe am Client verändern.
    stufe_fuer_naechste_anfrage: std::sync::Mutex<Option<String>>,
    network_policy: NetworkPolicy,
    request_debug: RequestDebugLogger,
    /// Token-Zählung jeder einzelnen Modell-Anfrage dieses Clients, in Reihenfolge der
    /// Anfragen. Der Runner holt sie per `take_usage_log` ab und meldet sie an die UI —
    /// so bleiben auch Nebenaufrufe (Verdichtung, Fakten-Scan, Abschluss-Prüfung) und
    /// verworfene Retry-Runden in der Gesamtsumme, nicht nur die Haupt-Runde.
    usage_log: std::sync::Mutex<Vec<UsageInfo>>,
    /// Setzt der Runner, sobald der Nutzer seinen Task abbricht: der Stream unten verlässt
    /// die Schleife beim nächsten Schnipsel, statt die Antwort noch bis zum Ende zu lesen.
    /// `None` bei Clients ohne Task-Zuordnung (Bildbeschreibung, eigenständige Nebenaufrufe).
    abort_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl LlmClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        api_url: String,
        api_key: Option<String>,
        model: Option<String>,
        temperature: Option<f32>,
        top_p: f32,
        top_k: u32,
        reasoning_effort: String,
        connect_timeout_secs: u64,
        network_policy: NetworkPolicy,
        workspace: &Path,
    ) -> Result<Self> {
        // Blacklist-Prüfung: verbotene Modelle sofort ablehnen.
        if let Some(ref m) = model {
            if is_blacklisted(m) {
                return Err(anyhow!(
                    "FEHLER: Modell '{}' ist gesperrt (unzuverlässig, ständige 429/leere Antworten). \
                     Wähle ein anderes Modell.",
                    m
                ));
            }
        }

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(connect_timeout_secs.max(1)))
            .build()?;

        // Hier noch einmal, damit auch ein direkt gesetzter Wert (Umgebungsvariable, alte
        // Config) eine der vier Stufen ergibt — und diese Stufe gilt ab jetzt prozessweit.
        // Die Oberfläche stellt sie über `setze_stufe_live` auch mitten in einer laufenden
        // Aufgabe um.
        setze_stufe_live(&normalize_reasoning_effort(&reasoning_effort, "medium"));

        Ok(Self {
            client,
            api_url,
            api_key,
            model,
            temperature,
            top_p,
            top_k,
            stufe_fuer_naechste_anfrage: std::sync::Mutex::new(None),
            network_policy,
            request_debug: RequestDebugLogger::new(workspace),
            usage_log: std::sync::Mutex::new(Vec::new()),
            abort_flag: None,
        })
    }

    /// Dem Client das Abbruch-Flag seines Tasks geben — siehe `abort_flag`.
    pub fn set_abort_flag(&mut self, flag: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        self.abort_flag = Some(flag);
    }

    /// Die Denk-Stufe, mit der dieser Client anfragt: die, die **gerade** gilt. Die
    /// Oberfläche kann sie mitten in der Aufgabe umstellen; der Wert aus der Config
    /// (Feld `reasoning_effort`) ist nur der Ausgangspunkt.
    pub fn reasoning_effort(&self) -> String {
        aktuelle_stufe()
    }

    /// Für die **nächste** Anfrage eine abweichende Denk-Stufe vorsehen — die Leiter bei
    /// leerer Antwort. Die eingestellte Stufe bleibt unverändert, die Überscheidung wirkt
    /// genau einmal (siehe `stufe_fuer_naechste_anfrage`).
    pub fn set_stufe_fuer_naechste_anfrage(&self, stufe: &str) {
        *self
            .stufe_fuer_naechste_anfrage
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(stufe.to_string());
    }

    /// Nebenaufrufe des Ablaufs — Verlauf zusammenfassen, Fakten prüfen, Aufgabe
    /// einordnen, Abschluss bewerten, Duplikate zusammenziehen. Das sind
    /// Klassifikationen, dafür muss das Modell nicht denken. Bei `high` verbrauchte so
    /// ein Aufruf 11.355 Denkzeichen und 107 Sekunden und schob sich zwischen die
    /// eigentlichen Runden (gemessen am 16.12.2026 in der Aufgabe pagoda/test: acht
    /// Haupt-Runden zu 8–27 s, dazwischen acht Extraktionen zu 18–107 s).
    pub async fn chat_nebenanruf(&self, messages: Vec<WireMessage>) -> Result<ModelResponse> {
        // Die Überscheidung wirkt genau eine Anfrage. Alle Nebenaufrufe laufen bewusst
        // inline nacheinander (nicht gespawnt), kann also keiner einem anderen vorgreifen.
        self.set_stufe_fuer_naechste_anfrage(NEBENAUFRUF_STUFE);
        self.chat_with_tools(messages, vec![], None, None).await
    }

    /// Wurde der Task dieses Clients abgebrochen?
    fn aborted(&self) -> bool {
        self.abort_flag
            .as_ref()
            .map(|f| f.load(std::sync::atomic::Ordering::SeqCst))
            .unwrap_or(false)
    }

    /// Antwortet der Modell-Server gerade auf `/health`?
    ///
    /// Nur für die FLUX-Warteschleife gebraucht (`agent::runner::flux_warten`): ein
    /// FLUX-Lauf fährt genau diesen Server für die Bildrechnung herunter, und ob er noch
    /// unten ist, entscheidet, ob gewartet wird. Kurze Frist — ein Server, der gerade
    /// hochfährt, nimmt Verbindungen an, bevor er fertig ist, und eine Anfrage ohne Frist
    /// würde dann hängen statt abbrechen.
    pub async fn server_erreichenbar(&self) -> bool {
        match tokio::time::timeout(
            std::time::Duration::from_secs(3),
            crate::api::health::check(&self.api_url, &self.network_policy),
        )
        .await
        {
            Ok(Ok(_)) => true,
            _ => false,
        }
    }

    /// Eine vom Parser abgelehnte Modellantwort in eine eigene Debug-Datei schreiben
    /// (wird vom Runner am Reject-Punkt aufgerufen).
    pub fn dump_invalid_response(&self, response_debug: &str) {
        self.request_debug.write_invalid_response(response_debug);
    }

    /// Einen Fehlschlag ins rollierende Fehler-Protokoll schreiben, der nie als Request
    /// ans Modell sichtbar wird — der Runner braucht das für den verschluckten Neuversuch
    /// bei leerer Antwort und für den Abbruch nach einer wirkungslosen Überlauf-Kürzung.
    pub fn log_error_event(&self, art: &str, details: serde_json::Value) {
        self.request_debug.write_error_event(art, details);
    }

    /// Die Token-Zählungen aller Anfragen seit der letzten Abholung, in Anfragen-
    /// Reihenfolge — die zuletzt beendete also als letztes Element. Leert das Protokoll.
    pub fn take_usage_log(&self) -> Vec<UsageInfo> {
        std::mem::take(&mut *self.usage_log.lock().unwrap())
    }

    pub async fn chat_with_tools(
        &self,
        messages: Vec<WireMessage>,
        tools: Vec<ToolDefinition>,
        thinking_line: Option<&str>,
        on_token: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<ModelResponse> {
        self.chat_with_tools_and_image(messages, tools, thinking_line, on_token, None, None)
            .await
    }

    /// Wie `chat_with_tools`, aber mit optionalem multimodalem Content-Block
    /// (`[{type:"text",...},{type:"image_url",...}]`), der NUR für diese eine
    /// abgehende Anfrage die zuletzt gesendete User-Message ersetzt — die
    /// übergebene `messages`-Liste (und damit die persistente Historie, aus der
    /// sie geklont wurde) bleibt unverändert Text. So sieht das lokale Modell
    /// ein per Chat angehängtes Bild direkt in der ersten Antwort, ohne dass der
    /// Gesprächsverlauf dauerhaft mit Base64-Bilddaten aufgebläht wird — das
    /// Bild muss dafür bei jeder folgenden Runde erneut übergeben werden.
    pub async fn chat_with_tools_and_image(
        &self,
        messages: Vec<WireMessage>,
        tools: Vec<ToolDefinition>,
        thinking_line: Option<&str>,
        on_token: Option<&(dyn Fn(&str) + Send + Sync)>,
        // Live-Callback für den Denktext (separat von `on_token`, damit die Oberfläche
        // ihn in eine eigene Denk-Leiste und nicht in die Antwort-Blase schreibt).
        on_reasoning: Option<&(dyn Fn(&str) + Send + Sync)>,
        image_override: Option<serde_json::Value>,
    ) -> Result<ModelResponse> {
        // Denk-Stufe für diese eine Anfrage festlegen: die vom Runner vorgesehene
        // Überscheidung, sonst die eingestellte. Sie wird VOR jeder Prüfung genommen,
        // damit sie auch bei einem früh zurückgegebenen Fehler nicht in die nächste
        // Anfrage hinüberläuft — die Stufe am Client selbst wird nie angefasst.
        let stufe = self
            .stufe_fuer_naechste_anfrage
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            // Ohne Überscheidung gilt die Stufe, die die Oberfläche JETZT eingestellt hat —
            // nicht die, die beim Start dieses Tasks galt.
            .unwrap_or_else(aktuelle_stufe);

        self.network_policy.check(&self.api_url)?;

        let mut request = json!({
            "messages": messages,
            "top_p": self.top_p,
            "top_k": self.top_k,
            "tools": tools,
            "parallel_tool_calls": false,
            "stream": true,
            "stream_options": { "include_usage": true },
        });

        if let Some(content) = image_override {
            if let Some(last_user) = request["messages"]
                .as_array_mut()
                .and_then(|list| list.iter_mut().rev().find(|m| m["role"] == "user"))
            {
                last_user["content"] = content;
            }
        }

        // Denk-Stufe aus der Config (Standard: medium). Bis 0.1.238 stand hier starr
        // "Thinking aus". WICHTIG für OpenRouter: "exclude", nicht "enabled: false" —
        // manche Modelle antworten auf das Abschalten mit 400 "Reasoning is mandatory".
        // exclude lässt sie denken, hält den Denktext aber aus der Antwort raus
        // (live verifiziert 2026-07-02). llama.cpp/Strata steuern über reasoning_effort.
        apply_reasoning(&mut request, &self.api_url, &stufe);

        // OpenRouter-spezifisch: Ausgabe-Budget deckeln — ohne max_tokens reserviert
        // OpenRouter das Modell-Maximum (z.B. 65k Tokens) vom Guthaben → 402 bei
        // kleinem Guthaben.
        //
        // BEWUSST KEIN provider.require_parameters mehr: das filtert Provider nach
        // ALLEN gesendeten Parametern — in Kombination mit "reasoning" ergab das für
        // Nicht-Reasoning-Modelle 404 "No endpoints found" (live-debuggt 2026-07-03).
        // Die Tool-Fähigkeit wird stattdessen an der Modell-Liste gesichert:
        // fetch_models zeigt nur noch Modelle mit "tools" in supported_parameters.
        if self.api_url.contains("openrouter.ai") {
            request["max_tokens"] = json!(8192);
        }

        // Temperatur nur senden, wenn gesetzt — sonst entscheidet der LLM-Server selbst.
        if let Some(temp) = self.temperature {
            request["temperature"] = json!(temp);
        }

        if let Some(model) = self.model.as_ref().filter(|value| !value.trim().is_empty()) {
            request["model"] = json!(model);
        }

        let started = Instant::now();
        // Bis zu 3 Wiederholungen bei transienten Verbindungsfehlern (Server startet
        // gerade neu, lädt das Modell, Verbindung abgerissen). Vorher killte ein
        // einziger Sekunden-Aussetzer des llama-servers den kompletten Task
        // ("connection closed before message completed", live 2026-07-04). Nur der
        // Sendeversuch wird wiederholt — es ist noch kein Token geflossen, der
        // Request ist also gefahrlos wiederholbar. Timeouts sind ausgenommen
        // (die dauern ohnehin lange und deuten nicht auf einen Neustart hin).
        const MAX_RETRIES: u32 = 3;
        let mut attempt: u32 = 0;
        let mut response = loop {
            let mut builder = self.client.post(&self.api_url).json(&request);
            if let Some(key) = self.api_key.as_ref().filter(|value| !value.is_empty()) {
                builder = builder.header("Authorization", format!("Bearer {key}"));
            }
            match builder.send().await {
                Ok(response) => break response,
                Err(error) => {
                    let transient =
                        (error.is_connect() || error.is_request()) && !error.is_timeout();
                    if transient && attempt < MAX_RETRIES {
                        attempt += 1;
                        tracing::warn!(
                            "LLM-Server kurz nicht erreichbar — Versuch {attempt}/{MAX_RETRIES} \
                            in {}s: {error}",
                            2 * attempt
                        );
                        tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64))
                            .await;
                        continue;
                    }
                    self.request_debug.write_transport_error(
                        &self.api_url,
                        &request,
                        started.elapsed(),
                        &error,
                    );
                    self.request_debug.log_round(
                        &request,
                        &json!({"error": "transport", "detail": error.to_string()}),
                    );
                    return Err(error.into());
                }
            }
        };

        let status = response.status();
        let status_code = status.as_u16();

        if !status.is_success() {
            let body_text = response.text().await.unwrap_or_default();
            self.request_debug.write_response_error(
                &self.api_url,
                &request,
                started.elapsed(),
                "http_status",
                Some(status_code),
                &format!("LLM request failed with status {status}"),
                Some(&body_text),
            );
            self.request_debug.log_round(
                &request,
                &json!({"error": "http_status", "status": status_code, "body": body_text}),
            );
            return Err(anyhow!(
                "LLM request failed with status {}: {}",
                status,
                body_text
            ));
        }

        // Streaming accumulation state
        let mut content_buf = String::new();
        // Rollierendes Fenster der letzten Zeichen für die Wiederholungserkennung unten —
        // bewusst getrennt von content_buf, damit der Check bei langen (legitimen)
        // Antworten O(Fenstergröße) statt O(ganze Antwort) pro Chunk bleibt.
        let mut repeat_window = String::new();
        // Der Denktext wird seit 0.1.246 von einem eigenen Wächter überwacht
        // (ReasoningLoopWatch) — derselbe Zähler, aber Maße, die zum Denktext passen.
        // Die Antwort-Maße haben dort falsch positiv eine fertige Modellantwort zerrissen.
        let mut reasoning_loop_watch = ReasoningLoopWatch::default();
        // Echte Token-Zählung des Servers (kommt im letzten Chunk).
        let mut last_usage: Option<crate::api::types::UsageInfo> = None;
        // Denk-Text dieser Runde: komplett für die Diagnose gezählt (leere Antwort trotz
        // Denktext → Dialekt-Warnung unten), als Text gesammelt für die Denk-Leiste und
        // die Zwei-Runden-Rückgabe an das Modell. Bewusst NUR das Ende behalten
        // (REASONING_KEEP_CHARS): ein Modell, das 30.000 Zeichen denkt, soll nicht die
        // Historie aufblähen — die letzten Zeichen sind außerdem genau die, in denen die
        // Entscheidung steht, die aus dem Denken hervorgegangen ist.
        let mut reasoning_chars: usize = 0;
        let mut reasoning_buf: String = String::new();
        // tool_slots[index] = (id, name, accumulated_args)
        let mut tool_slots: Vec<(String, String, String)> = Vec::new();
        let mut finish_reason: Option<String> = None;
        let mut token_count: u32 = 0;
        let mut sse_buf = String::new();
        let mut raw_body = String::new();
        let tty = std::io::stderr().is_terminal();
        // Gedimmter Denk-Spruch (thinking.txt) vor dem animierten Spinner + Token-Zähler.
        const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let mut spin: usize = 0;
        let status_prefix = thinking_line
            .map(|s| format!("\x1b[2m💭 {s}\x1b[0m  "))
            .unwrap_or_default();
        if tty {
            eprint!("\r\x1b[K{status_prefix}{} 0 tokens...", SPINNER[0]);
            let _ = std::io::stderr().flush();
        }

        'stream: loop {
            // Manueller Task-Abbruch: hier wird er als erstes bemerkt. Vorher lief der
            // Stream bis zum Ende weiter — der Nutzer hatte "Abgebrochen." im Fenster, aber
            // das Modell schrieb noch seine ganze Antwort zu Ende (und die Tokens waren weg).
            // Abbruch am nächsten Häppchen, die halbe Antwort wird dem Runner übergeben,
            // der den Task darüber sauber abschließt (siehe `cancelled()` im Runner).
            if self.aborted() {
                tracing::warn!(
                    "Modell-Stream verworfen: Task vom Nutzer abgebrochen \
                     ({token_count} Häppchen bisher gelesen)"
                );
                break 'stream;
            }
            let chunk = match response.chunk().await {
                Ok(Some(b)) => b,
                Ok(None) => break,
                Err(error) => {
                    if tty {
                        eprint!("\r\x1b[K");
                        let _ = std::io::stderr().flush();
                    }
                    self.request_debug.write_response_error(
                        &self.api_url,
                        &request,
                        started.elapsed(),
                        "read_stream_chunk",
                        Some(status_code),
                        &error.to_string(),
                        None,
                    );
                    self.request_debug.log_round(
                        &request,
                        &json!({"error": "read_stream_chunk", "detail": error.to_string()}),
                    );
                    return Err(anyhow!("SSE stream read error: {error}"));
                }
            };

            let text = String::from_utf8_lossy(&chunk);
            sse_buf.push_str(&text);
            raw_body.push_str(&text);

            // Process all complete SSE events (terminated by \n\n)
            while let Some(pos) = sse_buf.find("\n\n") {
                let event = sse_buf[..pos].to_string();
                sse_buf.drain(..pos + 2);

                for line in event.lines() {
                    let Some(json_str) = line.strip_prefix("data: ") else {
                        continue;
                    };
                    let json_str = json_str.trim();
                    if json_str == "[DONE]" {
                        continue;
                    }

                    let Ok(sc) = serde_json::from_str::<StreamChunk>(json_str) else {
                        continue;
                    };

                    if let Some(u) = sc.usage {
                        last_usage = Some(u);
                    }

                    for choice in sc.choices {
                        if let Some(fr) = choice.finish_reason {
                            if !fr.is_empty() {
                                finish_reason = Some(fr);
                            }
                        }
                        if let Some(text) = choice.delta.content {
                            if let Some(cb) = on_token {
                                cb(&text);
                            }
                            content_buf.push_str(&text);

                            // Wiederholungserkennung (siehe `repeat_loop_hit`): bricht die
                            // Runde ab, wenn die Antwort in einer Wiederholungsschleife
                            // festhängt.
                            if repeat_loop_hit(&mut repeat_window, &text) {
                                tracing::warn!(
                                    "LLM-Antwort in Wiederholungsschleife erkannt — Stream \
                                    nach {token_count} Tokens abgebrochen"
                                );
                                finish_reason = Some("loop_detected".to_string());
                                break 'stream;
                            }
                        }
                        if let Some(r) = choice.delta.reasoning {
                            reasoning_chars += r.chars().count();
                            if !r.is_empty() {
                                if let Some(cb) = on_reasoning {
                                    cb(&r);
                                }
                                reasoning_buf.push_str(&r);
                                let len = reasoning_buf.chars().count();
                                if len > REASONING_KEEP_CHARS {
                                    reasoning_buf = reasoning_buf
                                        .chars()
                                        .skip(len - REASONING_KEEP_CHARS)
                                        .collect();
                                }
                            }
                            // Schleifen-Schutz für die Denkphase — derselbe Zähler wie bei
                            // der Antwort, andere Maße (siehe ReasoningLoopWatch). Nötig
                            // ist er weiterhin: seit 0.1.239 ist Denken standardmäßig AN,
                            // und Horst hat bewusst keine Schritt- oder Zeitgrenze. Ein
                            // Modell, das in der Denkphase hängen bleibt (live-Form:
                            // endloses "I need to check the file first. I should check..."),
                            // verbraucht sonst ungehemmt Tokens, ohne dass je eine Antwort
                            // oder ein Tool-Call ankäme.
                            if reasoning_loop_watch.push(&r) {
                                tracing::warn!(
                                    "LLM-Denkphase in Wiederholungsschleife erkannt — \
                                    160-Zeichen-Abschnitt vierfach im 4.000-Zeichen-Fenster; \
                                    Stream nach {token_count} Häppchen abgebrochen \
                                    ({reasoning_chars} Denk-Zeichen)"
                                );
                                finish_reason = Some("loop_detected".to_string());
                                break 'stream;
                            }
                        }
                        if let Some(tc_deltas) = choice.delta.tool_calls {
                            for tc in tc_deltas {
                                while tool_slots.len() <= tc.index {
                                    tool_slots.push((String::new(), String::new(), String::new()));
                                }
                                if let Some(id) = tc.id {
                                    if !id.is_empty() {
                                        tool_slots[tc.index].0 = id;
                                    }
                                }
                                if let Some(func) = tc.function {
                                    if let Some(name) = func.name {
                                        tool_slots[tc.index].1.push_str(&name);
                                    }
                                    if let Some(args) = func.arguments {
                                        tool_slots[tc.index].2.push_str(&args);
                                    }
                                }
                            }
                        }
                    }

                    token_count += 1;
                    if tty && token_count % 8 == 0 {
                        let frame = SPINNER[spin % SPINNER.len()];
                        spin += 1;
                        eprint!("\r\x1b[K{status_prefix}{frame} {} tokens...", token_count);
                        let _ = std::io::stderr().flush();
                    }
                }
            }
        }

        // Clear counter line
        if tty {
            eprint!("\r\x1b[K");
            let _ = std::io::stderr().flush();
        }

        // Assemble ToolCalls from accumulated slots
        let tool_calls: Vec<ToolCall> = tool_slots
            .into_iter()
            .filter(|(_, name, _)| !name.is_empty())
            .map(|(id, name, args)| {
                let parsed = serde_json::from_str(&args)
                    .unwrap_or(serde_json::Value::Object(Default::default()));
                // Kanonisieren: manche Modelle liefern die Argumente doppelt
                // JSON-kodiert (als String) oder null — beides reparieren, sonst
                // findet die Validierung keine Felder und der Aufruf scheitert.
                let arguments = match parsed {
                    serde_json::Value::String(s) => serde_json::from_str(&s)
                        .unwrap_or(serde_json::Value::Object(Default::default())),
                    serde_json::Value::Null => serde_json::Value::Object(Default::default()),
                    other => other,
                };
                ToolCall {
                    id,
                    kind: "function".to_string(),
                    function: FunctionCall { name, arguments },
                }
            })
            .collect();

        // Debug: Tool-Calls vom LLM loggen (für Live-Monitoring über IPC)
        if !tool_calls.is_empty() {
            for tc in &tool_calls {
                info!(
                    "LLM tool_call: id={} function={} arguments={}",
                    tc.id, tc.function.name, tc.function.arguments
                );
            }
        }

        // Rettungsanker: Tool-Call als roher Text (<tool_call>…</tool_call>) statt über
        // die API-Struktur — typisch für lokales Qwen. Herausfischen und als echten
        // Tool-Call behandeln, der Tag-Müll verschwindet aus dem Antworttext.
        let mut content_buf = content_buf;
        let mut tool_calls = tool_calls;
        if tool_calls.is_empty() && content_buf.contains("tool_call>") {
            if let Some((cleaned, call)) =
                crate::api::native_tool::extract_native_tool_call(&content_buf)
            {
                tracing::info!(
                    "Nativer <tool_call> im Antworttext erkannt und übernommen: {}",
                    call.function.name
                );
                content_buf = cleaned;
                tool_calls.push(call);
            }
        }

        // Diagnose-Netz: Antwort leer, aber das Modell hat gedacht → das Modell hat seinen
        // Text ins Reasoning-Feld gesteckt (sollte durch "reasoning: enabled=false" im
        // Request nicht mehr passieren — falls doch, hier sichtbar machen).
        let mut dialect_warning = None;
        if content_buf.is_empty() && tool_calls.is_empty() && reasoning_chars > 0 {
            let detail = format!(
                "Modellantwort ohne Text/Tool-Calls, aber mit {reasoning_chars} Zeichen \
                Reasoning — Modell ignoriert die Reasoning-Abschaltung"
            );
            tracing::warn!("{detail}");
            dialect_warning = Some(detail);
        }

        let content = if content_buf.is_empty() {
            None
        } else {
            Some(content_buf)
        };

        // Bewusst NUR die Denk-Zeichenzahl im Debug-Protokoll, nie der Denktext selbst:
        // der Rohtext soll laut Absicht nirgends auf der Festplatte landen (der Nutzer
        // liest ihn live im Fenster), die Zahl reicht, um eine leere Antwort oder eine
        // Denk-Schleife nachzuvollziehen.
        self.request_debug.log_round(
            &request,
            &json!({
                "content": content,
                "tool_calls": tool_calls,
                "finish_reason": finish_reason,
                "completion_tokens": last_usage.as_ref().map(|u| u.completion_tokens),
                "prompt_tokens": last_usage.as_ref().map(|u| u.prompt_tokens),
                // Wie viel der Server aus seinem Prompt-Cache nahm — unterscheidet eine
                // warm beantwortete Runde von einer kalten, und genau damit steht oder
                // fällt die Leere-Erklärung (siehe `PromptTokensDetails`).
                "cached_tokens": last_usage.as_ref().map(|u| u.cached_tokens()),
                "reasoning_chars": reasoning_chars,
                "dialect_warning": dialect_warning,
                "elapsed_ms": started.elapsed().as_millis(),
            }),
        );

        // In das Anfrage-Protokoll aufnehmen, bevor `last_usage` in die Antwort wandert:
        // der Runner meldet damit JEDE Modell-Anfrage an die UI, nicht nur die Haupt-Runde.
        if let Some(u) = &last_usage {
            self.usage_log.lock().unwrap().push(u.clone());
        }

        let reasoning = if reasoning_buf.trim().is_empty() {
            None
        } else {
            Some(reasoning_buf)
        };

        Ok(ModelResponse {
            content,
            tool_calls,
            finish_reason,
            usage: last_usage,
            dialect_warning,
            reasoning,
        })
    }
}

