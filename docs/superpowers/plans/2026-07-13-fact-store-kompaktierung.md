# Fakten-Speicher für die Kontext-Kompaktierung Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ein zusätzlicher, robusterer Fakten-Speicher (`sessions/facts.json`) ergänzt die bestehende Prosa-Zusammenfassung bei der Kontext-Kompaktierung, damit Dateinamen, Entscheidungen, Fehler-Fixes, offene Aufgaben und das Projektziel über mehrere Kompaktierungs-Runden hinweg nicht mehr verwaschen oder verloren gehen.

**Architecture:** Neues Modul `src/agent/fact_store.rs` mit `Fact`/`FactStore` (Feld `goal: Option<String>` + `facts: Vec<Fact>`), persistiert neben `sessions/current.json`. Ein regelbasierter Kandidaten-Scanner (kein neuer Crate, manuelles Tokenizing analog zu `safety.rs`) liefert rohe Kandidaten; ein separater KI-Aufruf (nicht mit der bestehenden Prosa-Zusammenfassung kombiniert) dedupliziert/bewertet sie. Re-Einspeisung passiert automatisch bei jedem Task-Start über `ModelHistory::with_history`.

**Tech Stack:** Rust, serde/serde_json (bereits Abhängigkeit), keine neuen Crates.

## Global Constraints

- Keine Unit-Tests schreiben (Projekt-Konvention) — Verifikation pro Schritt nur über `cargo test` (reiner Kompilier-Check, da keine echten Tests existieren).
- Jede Code-Änderung bumpt Cargo.toml UND electron/package.json Version (Projekt-Konvention "eine Version = ein testbarer Stand").
- Kein neuer Crate für Regex — bestehendes Muster in `src/safety.rs` (`tokenize_shell_words`, manuelles Parsing) weiterverwenden.
- Der Fakten-Schritt ist durchgehend best effort: Ein Fehlschlag (Timeout, kaputtes JSON) darf die normale Kompaktierung und den laufenden Task NIE blockieren oder einen Fehler an den Nutzer melden.
- Nur committen, wenn im Rahmen dieses Plans explizit vorgesehen (jeder Task endet mit einem Commit-Schritt — das ist bereits die Freigabe für genau diesen einen Commit).

---

### Task 1: FactStore-Grundstruktur (Fact, FactStore, load/save)

**Files:**
- Create: `src/agent/fact_store.rs`
- Modify: `src/agent/mod.rs:1-4` (Modul registrieren)

**Interfaces:**
- Produces: `pub struct Fact { pub category: String, pub text: String }`, `pub struct FactStore { pub goal: Option<String>, pub facts: Vec<Fact> }`, `FactStore::load(workspace: &std::path::Path) -> Self`, `FactStore::save(&self, workspace: &std::path::Path) -> anyhow::Result<()>`, `fn facts_path(workspace: &std::path::Path) -> std::path::PathBuf`.

- [ ] **Step 1: `src/agent/fact_store.rs` anlegen**

```rust
//! Fakten-Speicher für die Kontext-Kompaktierung.
//!
//! Ergänzt die bestehende Prosa-Zusammenfassung (`Conversation.summary`) um einen
//! robusteren, strukturierten Speicher für stabile Einzelfakten (Dateien,
//! Entscheidungen, Fehler-Fixes, offene Aufgaben) und das übergeordnete
//! Projektziel — beides überlebt mehrere Kompaktierungs-Runden ohne das
//! schleichende Verwaschen einer wiederholt zusammengefassten Zusammenfassung.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fact {
    /// z.B. "Datei", "Entscheidung", "Fehler-Fix", "Offene Aufgabe" — freier Text,
    /// keine geschlossene Aufzählung (die KI wählt selbst eine passende Kategorie).
    pub category: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FactStore {
    /// Übergeordnetes Projekt-/Programmziel — eigenes, geschütztes Feld, kein
    /// Fakt unter vielen. Wird nur überschrieben, wenn die KI beim
    /// Fakten-Abgleich eine eindeutige, explizite Zielformulierung erkennt.
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub facts: Vec<Fact>,
}

fn facts_path(workspace: &Path) -> PathBuf {
    workspace.join("sessions").join("facts.json")
}

impl FactStore {
    pub fn load(workspace: &Path) -> Self {
        std::fs::read_to_string(facts_path(workspace))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, workspace: &Path) -> anyhow::Result<()> {
        let path = facts_path(workspace);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}
```

- [ ] **Step 2: Modul registrieren**

In `src/agent/mod.rs`, vor `pub mod history;` einfügen:

```rust
pub mod fact_store;
```

Die Datei sieht danach so aus:

```rust
pub mod context_janitor;
pub mod fact_store;
pub mod history;
pub mod runner;
pub mod tools;
```

- [ ] **Step 3: Kompilieren**

Run: `cargo test`
Expected: `Finished` ohne Fehler (reiner Kompilier-Check, keine echten Tests im Projekt).

- [ ] **Step 4: Version bumpen**

In `Cargo.toml` und `electron/package.json` die Version von `0.1.192` auf `0.1.193` setzen (exakter Ausgangswert kann inzwischen abweichen — immer den jeweils aktuellen Wert um genau 1 Patch-Level erhöhen).

- [ ] **Step 5: Commit**

```bash
git add src/agent/fact_store.rs src/agent/mod.rs Cargo.toml Cargo.lock electron/package.json
git commit -m "feat: FactStore-Grundstruktur für Kontext-Kompaktierung (0.1.193)"
```

---

### Task 2: Regelbasierter Kandidaten-Scanner

**Files:**
- Modify: `src/agent/fact_store.rs` (Funktion ergänzen)

**Interfaces:**
- Consumes: `crate::api::types::WireMessage` (Felder `role: String`, `content: Option<String>`).
- Produces: `pub fn extract_candidates(turns: &[WireMessage]) -> Vec<String>`.

- [ ] **Step 1: Funktion ergänzen**

Am Ende von `src/agent/fact_store.rs` anfügen:

```rust
/// Regelbasierter Scanner: findet Kandidaten-Textstellen in den zu faltenden
/// Turns, OHNE sie zu bewerten — die Einordnung "wichtig oder nicht" übernimmt
/// der KI-Aufruf in `Runner::dedupe_and_merge_facts`. Bewusst ohne Regex-Crate,
/// analog zum handgeschriebenen Tokenizing in `safety.rs`.
pub fn extract_candidates(turns: &[crate::api::types::WireMessage]) -> Vec<String> {
    const FILE_EXTENSIONS: &[&str] = &[
        ".rs", ".sh", ".toml", ".json", ".md", ".py", ".js", ".yml", ".yaml",
    ];
    const ERROR_MARKERS: &[&str] = &["FEHLER:", "ERROR:", "Error:", "Exit-Code", "Xid"];

    let mut out = Vec::new();
    for turn in turns {
        let Some(content) = turn.content.as_deref() else {
            continue;
        };

        // Backtick-Spans (Dateinamen, Befehle, Versionsnummern werden oft so erwähnt).
        let mut in_span = false;
        let mut current = String::new();
        for ch in content.chars() {
            if ch == '`' {
                if in_span && !current.trim().is_empty() {
                    out.push(current.trim().to_string());
                }
                current.clear();
                in_span = !in_span;
                continue;
            }
            if in_span {
                current.push(ch);
            }
        }

        // Wortweise: Dateiendungen, Versionsnummern (X.Y.Z), Fehler-Marker.
        for word in content.split_whitespace() {
            let trimmed = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '/' && c != '_' && c != '-');
            if trimmed.is_empty() {
                continue;
            }
            if FILE_EXTENSIONS.iter().any(|ext| trimmed.ends_with(ext)) {
                out.push(trimmed.to_string());
                continue;
            }
            if is_version_like(trimmed) {
                out.push(trimmed.to_string());
                continue;
            }
        }

        for marker in ERROR_MARKERS {
            if let Some(pos) = content.find(marker) {
                let snippet: String = content[pos..].chars().take(120).collect();
                out.push(snippet.trim().to_string());
            }
        }
    }

    out.sort();
    out.dedup();
    out
}

/// Grobe Heuristik für "X.Y.Z"-artige Versionsnummern (mind. zwei Punkte,
/// jedes Segment nur Ziffern).
fn is_version_like(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}
```

- [ ] **Step 2: Kompilieren**

Run: `cargo test`
Expected: `Finished` ohne Fehler.

- [ ] **Step 3: Version bumpen**

`Cargo.toml` und `electron/package.json`: Patch-Level um 1 erhöhen (z.B. `0.1.193` → `0.1.194`).

- [ ] **Step 4: Commit**

```bash
git add src/agent/fact_store.rs Cargo.toml Cargo.lock electron/package.json
git commit -m "feat: regelbasierter Kandidaten-Scanner für FactStore (0.1.194)"
```

---

### Task 3: Runner::dedupe_and_merge_facts (separater KI-Aufruf)

**Files:**
- Modify: `src/agent/runner/mod.rs` (neue Methode neben `summarize`, Import ergänzen)

**Interfaces:**
- Consumes: `crate::agent::fact_store::{Fact, FactStore}`, `self.client.chat_with_tools(messages: Vec<WireMessage>, tools: Vec<ToolDefinition>, thinking_line: Option<&str>, on_token: Option<&(dyn Fn(&str)+Send+Sync)>) -> Result<ModelResponse>` (bestehend, siehe `summarize()`), `resp.content: Option<String>`.
- Produces: `async fn dedupe_and_merge_facts(&self, store: &FactStore, candidates: &[String], old_turns: &[WireMessage]) -> Option<FactStore>`.

- [ ] **Step 1: Import ergänzen**

In `src/agent/runner/mod.rs`, Zeile 29 (`use crate::agent::history::ModelHistory;`) direkt davor einfügen:

```rust
use crate::agent::fact_store::{Fact, FactStore};
```

- [ ] **Step 2: Methode direkt nach `summarize()` einfügen**

`summarize()` endet aktuell mit dem Match-Block für `Err(e) => { warn!(...); None }` gefolgt von der schließenden `}` der Methode. Direkt danach (vor `ensure_sudo_password`) einfügen:

```rust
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

        let existing_facts_json = serde_json::to_string(&store.facts).unwrap_or_default();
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

        let raw = match self.client.chat_with_tools(messages, vec![], None, None).await {
            Ok(resp) => resp.content.unwrap_or_default(),
            Err(e) => {
                warn!("Fakten-Abgleich fehlgeschlagen: {e}");
                return None;
            }
        };

        parse_fact_store_json(&raw)
    }
```

- [ ] **Step 3: JSON-Parsing-Helfer als freie Funktion ergänzen**

Am Ende von `src/agent/runner/mod.rs` (außerhalb von `impl Runner`, z.B. direkt vor der letzten schließenden Klammer der Datei oder nach dem `impl`-Block) einfügen:

```rust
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
fn parse_fact_store_json(raw: &str) -> Option<FactStore> {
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
        facts: parsed.facts,
    })
}
```

- [ ] **Step 4: Kompilieren**

Run: `cargo test`
Expected: `Finished` ohne Fehler. Falls `unused import` oder `dead_code`-Warnungen für `dedupe_and_merge_facts`/`parse_fact_store_json` erscheinen: das ist an dieser Stelle im Plan erwartet, da die Methode erst in Task 4 aufgerufen wird — keine Warnung als Fehler behandeln, einfach mit Task 4 fortfahren.

- [ ] **Step 5: Version bumpen**

`Cargo.toml` und `electron/package.json`: Patch-Level um 1 erhöhen.

- [ ] **Step 6: Commit**

```bash
git add src/agent/runner/mod.rs Cargo.toml Cargo.lock electron/package.json
git commit -m "feat: separater KI-Aufruf zum Fakten-Abgleich (dedupe_and_merge_facts)"
```

---

### Task 4: Verdrahtung in maybe_compact() und compact_after_give_up()

**Files:**
- Modify: `src/agent/runner/mod.rs:744-833` (beide Methoden erweitern)

**Interfaces:**
- Consumes: `fact_store::extract_candidates(turns: &[WireMessage]) -> Vec<String>` (Task 2), `self.dedupe_and_merge_facts(&FactStore, &[String], &[WireMessage]) -> Option<FactStore>` (Task 3), `FactStore::load(&Path)`/`save(&self, &Path)` (Task 1).
- Produces: Beide Methoden schreiben best-effort nach `sessions/facts.json`, wenn der Fakten-Aufruf erfolgreich war.

- [ ] **Step 1: `maybe_compact()` erweitern**

In `src/agent/runner/mod.rs`, die bestehende `maybe_compact()`-Methode (aktuell endend mit dem `let _ = self.tx.send(BackendMsg::CompactionEvent { ... });` im Erfolgsfall) so erweitern, dass NACH dem bestehenden Senden des Events der Fakten-Schritt läuft. Die komplette Methode danach:

```rust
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

        let mut c = self.conv.lock().unwrap();
        c.take_oldest_for_compaction();
        c.set_summary(new_summary.clone());
        let _ = c.save();
        let tokens_after = c.estimated_tokens();
        drop(c);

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
```

- [ ] **Step 2: `compact_after_give_up()` genauso erweitern**

Analog die bestehende Methode danach:

```rust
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

        let mut c = self.conv.lock().unwrap();
        // Nur die damals gesehenen Turns entfernen — was seither dazukam, bleibt.
        let n = folded_turns.min(c.turns.len());
        c.turns.drain(..n);
        c.set_summary(new_summary.clone());
        let _ = c.save();
        let tokens_after = c.estimated_tokens();
        drop(c);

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
```

- [ ] **Step 3: Gemeinsamen Helfer `update_fact_store` ergänzen**

Direkt nach `compact_after_give_up()` (vor `summarize()`) einfügen — bündelt den in Schritt 1+2 identischen Ablauf, damit er nicht doppelt dasteht:

```rust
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
```

- [ ] **Step 4: `CompactionEvent` um `facts_updated` erweitern (Vorgriff für Kompilierbarkeit)**

Dieser Schritt gehört inhaltlich zu Task 5, wird aber HIER schon gebraucht, damit Task 4 überhaupt kompiliert (Task 4 setzt `facts_updated` bereits). In `src/ipc.rs`, die bestehende `CompactionEvent`-Variante:

```rust
    CompactionEvent {
        id: String,
        folded_turns: usize,
        tokens_before: usize,
        tokens_after: usize,
        old_summary: String,
        new_summary: String,
        failed: bool,
    },
```

ersetzen durch:

```rust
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
```

- [ ] **Step 5: Kompilieren**

Run: `cargo test`
Expected: `Finished` ohne Fehler.

- [ ] **Step 6: Version bumpen**

`Cargo.toml` und `electron/package.json`: Patch-Level um 1 erhöhen.

- [ ] **Step 7: Commit**

```bash
git add src/agent/runner/mod.rs src/ipc.rs Cargo.toml Cargo.lock electron/package.json
git commit -m "feat: FactStore-Update nach jeder Kompaktierung verdrahten"
```

---

### Task 5: Wieder-Einspeisung in ModelHistory::with_history

**Files:**
- Modify: `src/agent/history.rs:1-27`
- Modify: `src/agent/runner/mod.rs:684-685` (Aufrufstelle)

**Interfaces:**
- Consumes: `crate::agent::fact_store::FactStore` (Task 1).
- Produces: `ModelHistory::with_history(system_prompt: String, facts: &FactStore, summary: &str, prior_turns: Vec<WireMessage>) -> Self` (Signatur geändert — bricht absichtlich mit der alten 3-Parameter-Form, es gibt nur den einen Aufrufer in diesem Projekt).

- [ ] **Step 1: `with_history` erweitern**

In `src/agent/history.rs`, ganz oben den Import erweitern:

```rust
use crate::agent::fact_store::FactStore;
use crate::api::types::{ToolCall, WireMessage};
```

Die bestehende Methode:

```rust
    pub fn with_history(system_prompt: String, summary: &str, prior_turns: Vec<WireMessage>) -> Self {
        let mut messages = Vec::with_capacity(prior_turns.len() + 1);
        // Die Zusammenfassung MUSS in dieselbe (einzige) system-Message — viele
        // Chat-Templates (u.a. Qwen) erlauben nur eine system-Message am Anfang.
        let system = if summary.trim().is_empty() {
            system_prompt
        } else {
            format!(
                "{system_prompt}\n\nBisheriger Gesprächskontext (Zusammenfassung früherer Turns):\n{summary}"
            )
        };
        messages.push(WireMessage::text("system", system));
        messages.extend(prior_turns);
        Self { messages }
    }
```

ersetzen durch:

```rust
    pub fn with_history(
        system_prompt: String,
        facts: &FactStore,
        summary: &str,
        prior_turns: Vec<WireMessage>,
    ) -> Self {
        let mut messages = Vec::with_capacity(prior_turns.len() + 1);

        let mut system = system_prompt;

        if let Some(goal) = facts.goal.as_deref().filter(|g| !g.trim().is_empty()) {
            system.push_str(&format!("\n\nProjektziel: {goal}"));
        }

        if !facts.facts.is_empty() {
            system.push_str("\n\nBekannte Fakten aus früheren Kompaktierungen (bitte nicht widersprechen):");
            for fact in &facts.facts {
                system.push_str(&format!("\n- [{}] {}", fact.category, fact.text));
            }
        }

        // Die Zusammenfassung MUSS in dieselbe (einzige) system-Message — viele
        // Chat-Templates (u.a. Qwen) erlauben nur eine system-Message am Anfang.
        if !summary.trim().is_empty() {
            system.push_str(&format!(
                "\n\nBisheriger Gesprächskontext (Zusammenfassung früherer Turns):\n{summary}"
            ));
        }

        messages.push(WireMessage::text("system", system));
        messages.extend(prior_turns);
        Self { messages }
    }
```

- [ ] **Step 2: Aufrufstelle in runner/mod.rs anpassen**

In `src/agent/runner/mod.rs`, Zeile 684-685:

```rust
        let system = tools::system_prompt(&titles, &recalled, &action_notes, &skill_names);
        let history = ModelHistory::with_history(system, &summary, turns);
```

ersetzen durch:

```rust
        let system = tools::system_prompt(&titles, &recalled, &action_notes, &skill_names);
        let facts = FactStore::load(workspace);
        let history = ModelHistory::with_history(system, &facts, &summary, turns);
```

(`workspace: &Path` ist an dieser Stelle bereits als Funktionsparameter vorhanden — siehe `workspace: workspace.to_path_buf()` einige Zeilen weiter unten in derselben Funktion.)

- [ ] **Step 3: Kompilieren**

Run: `cargo test`
Expected: `Finished` ohne Fehler.

- [ ] **Step 4: Version bumpen**

`Cargo.toml` und `electron/package.json`: Patch-Level um 1 erhöhen.

- [ ] **Step 5: Commit**

```bash
git add src/agent/history.rs src/agent/runner/mod.rs Cargo.toml Cargo.lock electron/package.json
git commit -m "feat: FactStore wird bei jedem Task-Start in den System-Prompt eingespeist"
```

---

### Task 6: Praxistest in isolierter Instanz

**Files:**
- Keine Code-Änderung — reine Verifikation.

- [ ] **Step 1: Release-Binary bauen**

Run: `cargo build --release`
Expected: `Finished` ohne Fehler.

- [ ] **Step 2: Isolierte Instanz mit niedriger Kompaktierungs-Schwelle starten**

```bash
rm -rf /tmp/horst-facts-test && mkdir -p /tmp/horst-facts-test
HORST_WORKSPACE=/tmp/horst-facts-test /home/hubi/projekte/horst/target/release/horst > /tmp/horst-facts-test.log 2>&1 &
sleep 2
grep -oP 'HORST_WS_PORT=\K\d+' /tmp/horst-facts-test.log
```

- [ ] **Step 3: Über die WebSocket-IPC einen mehrere Runden langen Task senden**

Per Skill `connect-to-horst` verbinden (Port aus Schritt 2), eine Aufgabe schicken, die mehrere Dateinamen/Versionsnummern/Fehler erwähnt und lang genug ist, um mindestens eine Kompaktierung auszulösen (oder die Kompaktierungs-Schwelle temporär per `save_config`/`compact_percent` niedrig setzen, um das schneller zu erzwingen).

- [ ] **Step 4: `sessions/facts.json` von Hand prüfen**

```bash
cat /tmp/horst-facts-test/sessions/facts.json
```

Erwartet: gültiges JSON mit `goal` (falls im Gespräch ein klares Ziel genannt wurde) und einer `facts`-Liste mit den erwähnten Dateien/Fehlern — keine Duplikate, keine kommentarlos gelöschten alten Einträge.

- [ ] **Step 5: Prozess beenden und aufräumen**

```bash
kill %1
rm -rf /tmp/horst-facts-test /tmp/horst-facts-test.log
```

- [ ] **Step 6: Version final bumpen und Abschluss-Commit**

`Cargo.toml` und `electron/package.json`: Patch-Level um 1 erhöhen (letzter Versionsstand dieses Plans).

```bash
git add Cargo.toml Cargo.lock electron/package.json
git commit -m "chore: Version nach Praxistest des FactStore-Moduls"
```

Merge nach `master`/Installer-Paketierung bleibt wie immer Sache des Nutzers, erst nach dessen eigenem Praxistest der installierten App.
