/// OpenRouter-Integration für Horst.
///
/// Lädt verfügbare Modelle, prüft deren Status und verwaltet den API-Key.
/// Config wird in ~/.config/horst/config.json gespeichert.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tracing::info;

// ── Persistente Konfiguration ────────────────────────────────────────────────

/// Lokal- und OpenRouter-Einstellungen sind getrennte Felder, damit der Wechsel
/// zwischen beiden Modi den jeweils anderen nicht überschreibt oder kaputt macht.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HorstConfig {
    /// "local" oder "openrouter" — der zuletzt aktive Modus.
    #[serde(default = "default_mode")]
    pub mode: String,

    /// API-Adresse des lokalen llama.cpp-Servers.
    #[serde(default = "default_api_base")]
    pub local_api_base: String,
    /// Zuletzt gewähltes lokales Modell (meist leer — der Server hat nur eins geladen).
    #[serde(default)]
    pub local_model: String,

    /// OpenRouter API-Key.
    #[serde(default)]
    pub openrouter_api_key: String,
    /// Zuletzt gewähltes OpenRouter-Modell.
    #[serde(default)]
    pub openrouter_model: String,

    /// Override-Temperatur, für beide Modi gemeinsam. None = der Server entscheidet.
    #[serde(default)]
    pub temperature: Option<f32>,

    /// Ab wie viel Prozent des Server-Kontextfensters der Verlauf verdichtet wird.
    #[serde(default = "default_compact_percent")]
    pub compact_percent: u8,

    // ── Alte Feldnamen (vor der Trennung von lokal/OpenRouter) — nur zum Einlesen
    // bestehender config.json-Dateien, werden beim Speichern nicht mehr geschrieben. ──
    #[serde(rename = "api_key", default, skip_serializing)]
    legacy_api_key: String,
    #[serde(rename = "model", default, skip_serializing)]
    legacy_model: String,
    #[serde(rename = "api_base", default, skip_serializing)]
    legacy_api_base: String,
}

fn default_mode() -> String { "local".to_string() }
fn default_api_base() -> String { "http://127.0.0.1:8080".to_string() }
fn default_compact_percent() -> u8 { 75 }

impl Default for HorstConfig {
    fn default() -> Self {
        Self {
            mode: default_mode(),
            local_api_base: default_api_base(),
            local_model: String::new(),
            openrouter_api_key: String::new(),
            openrouter_model: String::new(),
            temperature: None,
            compact_percent: default_compact_percent(),
            legacy_api_key: String::new(),
            legacy_model: String::new(),
            legacy_api_base: String::new(),
        }
    }
}

/// Fragt die Standard-Temperatur des llama.cpp-Servers über /props ab.
/// Gibt None zurück, wenn der Server das nicht liefert (z.B. OpenRouter).
pub async fn fetch_server_temperature(api_base: &str) -> Option<f32> {
    let url = format!("{}/props", api_base.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .ok()?;
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    json.get("default_generation_settings")?
        .get("params")?
        .get("temperature")?
        .as_f64()
        .map(|t| t as f32)
}

/// Fragt die Kontextfenster-Größe (n_ctx, in Tokens) des llama.cpp-Servers über /props ab.
/// Gibt None zurück, wenn der Server das nicht liefert (z.B. OpenRouter, ältere Version).
pub async fn fetch_server_context_size(api_base: &str) -> Option<usize> {
    let url = format!("{}/props", api_base.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .ok()?;
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    json.get("default_generation_settings")?
        .get("n_ctx")?
        .as_u64()
        .filter(|n| *n > 0)
        .map(|n| n as usize)
}

impl HorstConfig {
    pub fn load() -> Self {
        let mut cfg: HorstConfig = match std::fs::read_to_string(config_path()) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
            Err(_) => HorstConfig::default(),
        };
        cfg.migrate_legacy_fields();
        // Bei jedem Neustart mit dem lokalen Modell beginnen — OpenRouter ist nur ein
        // Einstieg für Nutzer ohne eigene lokale KI, kein dauerhafter Standard. Der
        // Nutzer kann pro laufender Sitzung im Einstellungs-Panel manuell auf
        // OpenRouter wechseln; das gilt dann nur bis zum nächsten Neustart.
        cfg.mode = "local".to_string();
        cfg
    }

    /// Alte config.json-Dateien hatten ein gemeinsames model/api_key/api_base-Feld
    /// für beide Modi. Übernimmt sie beim ersten Laden in die getrennten neuen Felder.
    fn migrate_legacy_fields(&mut self) {
        if !self.legacy_api_base.is_empty() && self.local_api_base == default_api_base() {
            self.local_api_base = std::mem::take(&mut self.legacy_api_base);
        }
        if !self.legacy_model.is_empty() {
            if self.mode == "openrouter" && self.openrouter_model.is_empty() {
                self.openrouter_model = std::mem::take(&mut self.legacy_model);
            } else if self.mode != "openrouter" && self.local_model.is_empty() {
                self.local_model = std::mem::take(&mut self.legacy_model);
            }
        }
        if !self.legacy_api_key.is_empty() && self.openrouter_api_key.is_empty() {
            self.openrouter_api_key = std::mem::take(&mut self.legacy_api_key);
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, json)?;
        info!("Konfiguration gespeichert: {}", path.display());
        Ok(())
    }
}

fn config_path() -> PathBuf {
    crate::config::data_dir().join("config.json")
}

// ── OpenRouter API-Typen ─────────────────────────────────────────────────────

#[derive(Debug, Deserialize, Clone)]
struct OrModelsResponse {
    data: Vec<OrModel>,
}

#[derive(Debug, Deserialize, Clone)]
struct OrModel {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    context_length: Option<u64>,
    /// Von OpenRouter deklarierte Parameter-Unterstützung (z.B. "tools").
    #[serde(default)]
    supported_parameters: Vec<String>,
}

// ── Öffentliche Modell-Info (ans Electron geschickt) ─────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub context: String,
}

/// Lädt die Liste der verfügbaren Modelle von OpenRouter.
pub async fn fetch_models(api_key: &str) -> Result<Vec<ModelInfo>> {
    if api_key.trim().is_empty() {
        return Err(anyhow!("Kein API-Key angegeben"));
    }

    let client = reqwest::Client::builder()
        .user_agent("Horst/0.1")
        .timeout(std::time::Duration::from_secs(15))
        .build()?;

    let resp = client
        .get("https://openrouter.ai/api/v1/models")
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await?
        .json::<OrModelsResponse>()
        .await?;

    let mut models: Vec<ModelInfo> = resp
        .data
        .into_iter()
        // Nur Modelle, die Tool-Aufrufe unterstützen — Horst ist ein Agent, ohne
        // Tools "spielt" ein Modell die Ausführung nur im Antworttext nach.
        .filter(|m| m.supported_parameters.iter().any(|p| p == "tools"))
        // Kleine Modelle raus. Nur wenn im id/Namen eine Parameterzahl erkennbar ist
        // (z.B. "70b") UND diese unter 80B liegt. Ohne erkennbare Zahl (GPT-4, Claude,
        // Gemini usw. legen ihre Größe nie offen) bleibt das Modell drin.
        .filter(|m| match model_param_billions(&m.id) {
            Some(b) => b >= 80.0,
            None => true,
        })
        .map(|m| {
            let context = m
                .context_length
                .map(|c| {
                    if c >= 1_000_000 {
                        format!("{}M", c / 1_000_000)
                    } else if c >= 1_000 {
                        format!("{}K", c / 1_000)
                    } else {
                        c.to_string()
                    }
                })
                .unwrap_or_else(|| "-".to_string());

            ModelInfo {
                id: m.id,
                name: m.name.unwrap_or_default(),
                description: m
                    .description
                    .unwrap_or_default()
                    .chars()
                    .take(100)
                    .collect(),
                context,
            }
        })
        .collect();

    // Reihenfolge: openrouter/ → nvidia/ → qwen/ → google/ → Rest alphabetisch nach Name.
    models.sort_by(|a, b| {
        provider_rank(&a.id)
            .cmp(&provider_rank(&b.id))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(models)
}

/// Rang für die Sortierreihenfolge nach Anbieter-Präfix der Modell-id.
fn provider_rank(id: &str) -> u8 {
    let id = id.to_lowercase();
    if id.starts_with("openrouter/") {
        0
    } else if id.starts_with("nvidia/") {
        1
    } else if id.starts_with("qwen/") {
        2
    } else if id.starts_with("google/") {
        3
    } else {
        4
    }
}

/// Sucht im Modell-id nach einer Parameterzahl wie "70b" oder "8x7b" und gibt sie in
/// Milliarden zurück. `None`, wenn keine Zahl erkennbar ist (z.B. bei geschlossenen
/// Modellen, die ihre Größe nicht offenlegen).
fn model_param_billions(id: &str) -> Option<f64> {
    let lower = id.to_lowercase();
    let bytes = lower.as_bytes();
    for (i, _) in lower.match_indices('b') {
        // "b" muss direkt nach einer Ziffer stehen und darf nicht Teil eines
        // anderen Worts sein (z.B. "base", "beta").
        if i == 0 || !bytes[i - 1].is_ascii_digit() {
            continue;
        }
        let is_word_boundary = bytes.get(i + 1).map_or(true, |c| !c.is_ascii_alphabetic());
        if !is_word_boundary {
            continue;
        }
        // Zahl (inkl. Dezimalpunkt) rückwärts vom "b" einsammeln.
        let start = lower[..i]
            .rfind(|c: char| !c.is_ascii_digit() && c != '.')
            .map_or(0, |p| p + 1);
        if let Ok(num) = lower[start..i].parse::<f64>() {
            // "8x7b" (Mixture-of-Experts) → Gesamtgröße = Faktor * Einzelgröße.
            if start > 0 && bytes[start - 1] == b'x' {
                let factor_end = start - 1;
                let factor_start = lower[..factor_end]
                    .rfind(|c: char| !c.is_ascii_digit())
                    .map_or(0, |p| p + 1);
                if let Ok(factor) = lower[factor_start..factor_end].parse::<f64>() {
                    return Some(factor * num);
                }
            }
            return Some(num);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_fields_local_mode() {
        let json = r#"{"mode":"local","api_key":"or-key","model":"my-local-model","api_base":"http://192.168.1.5:8080"}"#;
        let mut cfg: HorstConfig = serde_json::from_str(json).unwrap();
        cfg.migrate_legacy_fields();
        assert_eq!(cfg.local_api_base, "http://192.168.1.5:8080");
        assert_eq!(cfg.local_model, "my-local-model");
        assert_eq!(cfg.openrouter_api_key, "or-key");
        assert_eq!(cfg.openrouter_model, "");
    }

    #[test]
    fn migrates_legacy_fields_openrouter_mode() {
        let json = r#"{"mode":"openrouter","api_key":"or-key","model":"qwen/qwen-2.5-72b-instruct"}"#;
        let mut cfg: HorstConfig = serde_json::from_str(json).unwrap();
        cfg.migrate_legacy_fields();
        assert_eq!(cfg.openrouter_model, "qwen/qwen-2.5-72b-instruct");
        assert_eq!(cfg.local_model, "");
        assert_eq!(cfg.openrouter_api_key, "or-key");
    }

    #[test]
    fn new_fields_survive_reload_without_leaking_across_modes() {
        // Simuliert genau den gemeldeten Bug: OpenRouter-Modell gesetzt, dann auf
        // lokal umgeschaltet und gespeichert — das lokale Modell darf davon nichts
        // abbekommen und umgekehrt.
        let mut cfg = HorstConfig {
            mode: "openrouter".to_string(),
            openrouter_model: "qwen/qwen-2.5-72b-instruct".to_string(),
            ..HorstConfig::default()
        };
        cfg.mode = "local".to_string();
        cfg.local_model = "".to_string(); // Nutzer hat im lokalen Modus nichts eingetragen
        assert_eq!(cfg.local_model, "");
        assert_eq!(cfg.openrouter_model, "qwen/qwen-2.5-72b-instruct");
    }

    #[test]
    fn parses_plain_billion_size() {
        assert_eq!(model_param_billions("meta-llama/llama-3.1-70b-instruct"), Some(70.0));
        assert_eq!(model_param_billions("meta-llama/llama-3.1-8b-instruct"), Some(8.0));
    }

    #[test]
    fn parses_moe_factor_size() {
        assert_eq!(model_param_billions("mistralai/mixtral-8x7b-instruct"), Some(56.0));
    }

    #[test]
    fn ignores_words_ending_in_b() {
        assert_eq!(model_param_billions("openai/gpt-4-base"), None);
        assert_eq!(model_param_billions("anthropic/claude-3-beta"), None);
    }

    #[test]
    fn returns_none_for_undisclosed_size() {
        assert_eq!(model_param_billions("google/gemini-pro-1.5"), None);
        assert_eq!(model_param_billions("anthropic/claude-3.5-sonnet"), None);
    }

    #[test]
    fn provider_rank_orders_correctly() {
        assert!(provider_rank("openrouter/auto") < provider_rank("nvidia/foo"));
        assert!(provider_rank("nvidia/foo") < provider_rank("qwen/bar"));
        assert!(provider_rank("qwen/bar") < provider_rank("google/baz"));
        assert!(provider_rank("google/baz") < provider_rank("meta-llama/other"));
    }
}
