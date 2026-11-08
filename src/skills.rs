//! Mini-Skill-System: Anleitungen, die NUR BEI BEDARF in den Kontext geladen werden.
//!
//! Markdown-Dateien in ~/.local/share/horst/skills/ — im System-Prompt steht dauerhaft
//! nur die Namensliste (eine Zeile), den Volltext holt das Modell über das Werkzeug
//! `lies_anleitung`. Der Nutzer kann die Dateien frei editieren und eigene dazulegen;
//! Horst legt nur fehlende Standard-Anleitungen an und überschreibt nie.

use std::path::PathBuf;
use tracing::info;

/// Zeichen-Obergrenze pro Anleitung (schützt den Kontext vor versehentlichen Monstern).
const SKILL_MAX_CHARS: usize = 8_000;

/// Der Ordner, in dem die Anleitungen liegen. `auslieferung` braucht ihn, um dieselben
/// Pfade zu erneuern, die `ensure_default_skills` anlegt.
pub fn skills_ordner() -> PathBuf {
    crate::config::data_dir().join("skills")
}

fn skills_dir() -> PathBuf {
    skills_ordner()
}

/// Die mitgelieferte Plan-Anleitung — die abgespeckte Essenz eines
/// "Implementierungsplan schreiben"-Workflows, zugeschnitten auf Horsts Werkzeuge.
/// Deckt nur das SCHREIBEN des Plans ab; das Abarbeiten steht in DEFAULT_PLAN_ABARBEITEN
/// (analog zur Trennung writing-plans/executing-plans im Original-Vorbild).
const DEFAULT_PLANEN: &str = include_str!("skills/planen.md");

/// Die mitgelieferte Anleitung zum Abarbeiten eines bereits geschriebenen Plans —
/// Gegenstück zu DEFAULT_PLANEN, verdichtet aus Claude Codes "executing-plans"-Skill.
const DEFAULT_PLAN_ABARBEITEN: &str = include_str!("skills/plan-abarbeiten.md");

/// Verdichtet aus Claude Codes "systematic-debugging"-Skill: Ursache finden, statt
/// wild herumzuprobieren — zugeschnitten auf Horstis Werkzeuge (run_shell, read_file).
const DEFAULT_DEBUG: &str = include_str!("skills/fehler-systematisch-beheben.md");

/// Verdichtet aus Claude Codes "verification-before-completion"-Skill: keine
/// Erfolgsmeldung ohne frischen Beleg — für ALLE Abschlussmeldungen, nicht nur Code
/// (die write_file/edit_file-Regel deckt schon den Code-Fall separat ab).
const DEFAULT_VERIFY: &str = include_str!("skills/vor-fertig-melden-pruefen.md");

/// Die mitgelieferte Anleitung zum Einrichten eines lokalen KI-Servers — der
/// wichtigste Erst-Task für neue Nutzer, die explizit llama.cpp selbst wollen.
/// Für die meisten Nutzer sind fertige Programme (Ollama, LM Studio) der einfachere
/// Weg (siehe Willkommens-Dialog/Einstellungen) — diese Anleitung ist für alle, die
/// ausdrücklich "richte mir llama.cpp ein" sagen oder volle Kontrolle wollen.
const DEFAULT_KI_SERVER: &str = include_str!("skills/lokalen-ki-server-installieren.md");

/// Die mitgelieferte Anleitung zum Bilder erzeugen mit FLUX. Ohne sie kennt Horst das
/// fertige Umschalt-Skript nicht und würde versuchen, Modellserver und Bildrechnung
/// gleichzeitig laufen zu lassen — was auf einem vollen Speicher scheitert. Der Pfad in
/// dieser Anleitung ist derselbe, den `flux_umschalter` beim Start schreibt.
const DEFAULT_FLUX: &str = include_str!("skills/flux-umschalter.md");

/// Die ausgelieferten Anleitungen: Dateiname und Inhalt, genau so, wie Horst sie
/// ausliefert. `ensure_default_skills` legt damit fehlende an, `auslieferung` erneuert
/// vorhandene — beide aus derselben Liste, damit kein Pfad zwei Mal gepflegt wird.
pub fn ausgelieferte_anleitungen() -> Vec<(&'static str, &'static str)> {
    vec![
        ("planen.md", DEFAULT_PLANEN),
        ("plan-abarbeiten.md", DEFAULT_PLAN_ABARBEITEN),
        ("lokalen-ki-server-installieren.md", DEFAULT_KI_SERVER),
        ("fehler-systematisch-beheben.md", DEFAULT_DEBUG),
        ("vor-fertig-melden-pruefen.md", DEFAULT_VERIFY),
        ("flux-umschalter.md", DEFAULT_FLUX),
    ]
}

/// Legt den Skill-Ordner und fehlende Standard-Anleitungen an. Vorhandene Dateien
/// werden NIE überschrieben — Nutzer-Änderungen bleiben erhalten.
pub fn ensure_default_skills() {
    let dir = skills_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        info!("Skill-Ordner konnte nicht angelegt werden: {e}");
        return;
    }
    for (file, content) in ausgelieferte_anleitungen() {
        let path = dir.join(file);
        if !path.exists() {
            if std::fs::write(&path, content).is_ok() {
                info!("Standard-Anleitung angelegt: {}", path.display());
            }
        }
    }
}

/// Namen aller verfügbaren Anleitungen (Dateistämme der .md-Dateien, sortiert).
pub fn list_skills() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(skills_dir())
        .map(|entries| {
            entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
                .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Liest eine Anleitung. Der Name wird streng geprüft (kein Pfad-Ausbruch möglich).
pub fn read_skill(name: &str) -> Option<String> {
    let name = name.trim().trim_end_matches(".md");
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let content = std::fs::read_to_string(skills_dir().join(format!("{name}.md"))).ok()?;
    Some(content.chars().take(SKILL_MAX_CHARS).collect())
}
