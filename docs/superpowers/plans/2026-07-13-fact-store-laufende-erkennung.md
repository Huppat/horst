# FactStore: Laufende Aufgaben-Erkennung Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `sessions/facts.json` wird nicht mehr nur bei einer Kompaktierung befüllt,
sondern ab Aufgaben-Erkennung laufend während der gesamten Aufgabe — und bei
Abschluss wieder geleert.

**Architektur:** Bestehende, bereits im Runner produktive Embedding-Klassifikatoren
(`is_mutation_request`/`is_pure_question`/`is_pure_acknowledgment`) liefern die
billige Aufgaben-Erkennung ohne neuen Code. Ein einziger KI-Aufruf beim ersten
`setze_plan`/`frage_nutzer` einer Aufgabe legt fest, welche Art von Information
wichtig ist (`watch_categories`). Danach läuft nach jeder Nutzereingabe und jedem
Tool-Ergebnis ein rein embedding-basierter Vergleich gegen diese Kategorien —
kein KI-Aufruf mehr im heißen Pfad.

**Tech Stack:** Rust, bestehende `crate::api::embeddings` (BGE-M3 über
llama.cpp), bestehendes `FactStore`-Modul (`src/agent/fact_store.rs`).

## Global Constraints

- Keine Unit-Tests anlegen (Projekt-Konvention) — Verifikation über `cargo test`
  als reinen Compile-Check und über eine echte, laufende Horst-Instanz.
- `Cargo.toml` und `electron/package.json` Version bei JEDEM Task hochzählen
  (aktuell 0.1.197 → weiter hochlaufend, ein Task = ein Patch).
- `cargo test` pro Task, NICHT `cargo build --release` (Projekt-Konvention,
  siehe `[[cargo-check-statt-release-build]]`).
- Kein Commit ohne explizite Aufforderung — nach jedem Task nur lokal fertig,
  Commit erst wenn angefordert.
- `compact_after_give_up()`s bestehender Fakten-Hook (`update_fact_store`)
  bleibt unverändert bestehen. `maybe_compact()`s Hook wird stillgelegt, aber
  nicht gelöscht.

---

### Task 1: `FactStore` um `watch_categories` und Lebenszyklus-Methoden erweitern

**Files:**
- Modify: `src/agent/fact_store.rs:20-51`

**Interfaces:**
- Produziert: `FactStore.watch_categories: Vec<String>`, `FactStore::reset_for_task(goal: String)`, `FactStore::clear()` — von späteren Tasks genutzt.

- [ ] **Step 1: `watch_categories`-Feld ergänzen**

In `src/agent/fact_store.rs`, `FactStore`-Struct erweitern:

```rust
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FactStore {
    /// Übergeordnetes Projekt-/Programmziel — eigenes, geschütztes Feld, kein
    /// Fakt unter vielen. Wird nur überschrieben, wenn die KI beim
    /// Fakten-Abgleich eine eindeutige, explizite Zielformulierung erkennt.
    #[serde(default)]
    pub goal: Option<String>,
    /// Von `Runner::assess_task` einmalig zu Aufgabenbeginn festgelegt: welche
    /// Art von Information für DIESE Aufgabe wichtig ist. Referenz für den
    /// laufenden, rein embedding-basierten Scanner (siehe Task 3) — ohne
    /// diese Liste hätte der Scanner nichts, wogegen er neue Funde vergleichen
    /// könnte.
    #[serde(default)]
    pub watch_categories: Vec<String>,
    #[serde(default)]
    pub facts: Vec<Fact>,
}
```

- [ ] **Step 2: Lebenszyklus-Methoden ergänzen**

Direkt unter dem bestehenden `impl FactStore` Block (nach `save`, vor der
schließenden `}` in Zeile 51):

```rust
    /// Neue Aufgabe erkannt: verwirft alte Fakten/Kategorien einer vorigen,
    /// evtl. nie abgeschlossenen Aufgabe (z.B. nach einem Give-up) und startet
    /// mit nur dem neuen Ziel — Fakten gehören zu GENAU EINER Aufgabe, nicht
    /// zur ganzen Sitzung.
    pub fn reset_for_task(goal: String) -> Self {
        Self {
            goal: Some(goal),
            watch_categories: Vec::new(),
            facts: Vec::new(),
        }
    }

    /// Aufgabe komplett abgeschlossen — die Fakten dieser Aufgabe werden nicht
    /// mehr gebraucht.
    pub fn clear() -> Self {
        Self::default()
    }
```

- [ ] **Step 3: Version hochzählen**

`Cargo.toml` und `electron/package.json`: `0.1.197` → `0.1.198`.

- [ ] **Step 4: Kompilieren prüfen**

Run: `cargo test`
Expected: kompiliert, bestehende 11 Tests laufen unverändert durch (die neuen
Felder/Methoden werden noch nirgends aufgerufen).

---

### Task 2: Aufgaben-Erkennung + sofortiges Ziel-Schreiben in `Runner::new`

**Files:**
- Modify: `src/agent/runner/mod.rs:676-687` (Berechnung der Klassifikations-Flags, `FactStore::load`)
- Modify: `src/agent/runner/mod.rs:704-708` (`plan_mode_instruction`-Feld)
- Modify: `src/agent/runner/mod.rs:212-288` (`Runner`-Struct — neues Feld)

**Interfaces:**
- Konsumiert: `is_mutation_request`, `is_pure_question`, `is_pure_acknowledgment`, `current_user_text` (alle bereits lokal in `new()` vorhanden), `FactStore::reset_for_task` (Task 1).
- Produziert: `Runner.is_task_instruction: bool` — von Task 4/5 gelesen.

- [ ] **Step 1: `is_task_instruction` ableiten und Fakten sofort schreiben**

In `src/agent/runner/mod.rs`, direkt nach Zeile 682 (`is_pure_acknowledgment`-Berechnung), VOR Zeile 686 (`let facts = FactStore::load(workspace);`):

```rust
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

        let facts = if is_task_instruction {
            let fresh = FactStore::reset_for_task(current_user_text.clone());
            let _ = fresh.save(workspace);
            fresh
        } else {
            FactStore::load(workspace)
        };
```

Die bestehende Zeile `let facts = FactStore::load(workspace);` entfällt (durch
den Block oben ersetzt).

- [ ] **Step 2: Feld zur `Runner`-Struct hinzufügen**

In `src/agent/runner/mod.rs`, nach Zeile 260 (`is_pure_acknowledgment: bool,`):

```rust
    /// Einmalig beim Task-Start berechnet — siehe Kommentar bei der Ableitung
    /// in `new()`. Steuert, ob die konsequente Plan-Phase (Task 4) automatisch
    /// aktiviert wird und ob der laufende Fakten-Scanner (Task 5) für diesen
    /// Task überhaupt aktiv ist.
    is_task_instruction: bool,
```

- [ ] **Step 3: Feld im Konstruktor-Aufruf setzen**

In `src/agent/runner/mod.rs`, nach Zeile 736 (`is_pure_acknowledgment,`):

```rust
            is_task_instruction,
```

- [ ] **Step 4: Version hochzählen**

`0.1.198` → `0.1.199`.

- [ ] **Step 5: Kompilieren prüfen**

Run: `cargo test`
Expected: kompiliert. `is_task_instruction` wird jetzt gesetzt, aber noch nicht
gelesen außer im eigenen Konstruktor — ggf. meldet `cargo test` eine
`unused`-Warnung für das Feld, falls Rust das Feld vor Task 4 als ungenutzt
markiert (kein Fehler, nur Warnung; wird mit Task 4 hinfällig).

---

### Task 3: Laufender, embedding-basierter Fakten-Scanner

**Files:**
- Modify: `src/agent/fact_store.rs` (neue Funktion, ans Dateiende)

**Interfaces:**
- Konsumiert: `crate::api::embeddings::embed`/`cosine` (bestehend, `src/api/embeddings.rs`), `extract_candidates` (bestehend, Task 2 der Ursprungs-Implementierung).
- Produziert: `pub async fn scan_for_facts(api_base: &str, watch_categories: &[String], text: &str) -> Vec<Fact>` — von Task 5 genutzt.

- [ ] **Step 1: Scan-Funktion schreiben**

Ans Ende von `src/agent/fact_store.rs` anfügen:

```rust
/// Schwellwert für "der Fund passt zu einer Kategorie" — gleicher Startwert
/// wie bei `Memory::recall_semantic` (siehe `src/memory.rs`), dort seit
/// Version 0.1.135 im produktiven Einsatz.
const WATCH_MIN_SIMILARITY: f32 = 0.55;

/// Laufende, günstige Prüfung OHNE KI-Aufruf: nimmt einen einzelnen neuen
/// Text (eine Nutzereingabe oder ein Tool-Ergebnis), filtert grob per
/// `extract_candidates`-Logik auf Satz-/Wortebene vor und vergleicht die
/// Fundstellen per Embedding-Kosinus-Ähnlichkeit gegen `watch_categories`.
/// Läuft nach JEDER Ein-/Ausgabe einer laufenden Aufgabe (siehe Runner,
/// Task 5) — muss deshalb ohne KI-Aufruf auskommen, sonst ein zusätzlicher
/// Server-Roundtrip pro Runde.
pub async fn scan_for_facts(
    api_base: &str,
    watch_categories: &[String],
    text: &str,
) -> Vec<Fact> {
    if watch_categories.is_empty() || text.trim().is_empty() {
        return Vec::new();
    }

    // Referenz-Vektoren pro Aufruf frisch holen (kein Cache: watch_categories
    // ändern sich pro Aufgabe, ein statischer OnceCell wie bei den
    // Runner-Klassifikatoren wäre hier falsch, weil die Kategorien selbst
    // variieren statt konstant zu sein).
    let mut category_vecs = Vec::with_capacity(watch_categories.len());
    for cat in watch_categories {
        match crate::api::embeddings::embed(api_base, cat).await {
            Some(v) => category_vecs.push((cat.clone(), v)),
            None => return Vec::new(), // kein Embedding-Server: kein Scan möglich
        }
    }

    // Grobe Vorauswahl über den bestehenden, billigen Kandidaten-Scanner
    // PLUS den vollen Text selbst (ein Fund kann auch ohne Backtick/Dateiendung
    // wichtig sein, z.B. "Firefox-apt ist nur ein Snap-Shim").
    let pseudo_turn = crate::api::types::WireMessage::text("assistant", text);
    let mut snippets = extract_candidates(std::slice::from_ref(&pseudo_turn));
    snippets.push(text.trim().to_string());

    let mut out = Vec::new();
    for snippet in snippets {
        let Some(vec) = crate::api::embeddings::embed(api_base, &snippet).await else {
            continue;
        };
        if let Some((category, sim)) = category_vecs
            .iter()
            .map(|(cat, cv)| (cat.clone(), crate::api::embeddings::cosine(&vec, cv)))
            .fold(None, |best: Option<(String, f32)>, cur| match &best {
                Some((_, b)) if *b >= cur.1 => best,
                _ => Some(cur),
            })
        {
            if sim >= WATCH_MIN_SIMILARITY {
                out.push(Fact { category, text: snippet });
            }
        }
    }
    out
}
```

- [ ] **Step 2: Version hochzählen**

`0.1.199` → `0.1.200`.

- [ ] **Step 3: Kompilieren prüfen**

Run: `cargo test`
Expected: kompiliert (Funktion wird noch nirgends aufgerufen außer evtl.
Compiler-Warnung `dead_code` bis Task 5 sie verdrahtet).

---

### Task 4: Konsequente Plan-Phase automatisch aktivieren

**Files:**
- Modify: `src/agent/runner/mod.rs:704-708`

**Interfaces:**
- Konsumiert: `Runner.is_task_instruction` (Task 2), bestehende `PLAN_MODE_INSTRUCTION`-Konstante (Zeile 98-100).

- [ ] **Step 1: Bedingung erweitern**

`PLAN_MODE_INSTRUCTION` wurde bisher nur gesetzt, wenn der Nutzer den
Plan-Modus-Button aktiviert hat (`plan_mode: bool`-Parameter). Jetzt IMMER
zusätzlich bei erkannter Aufgabenstellung aktivieren — das ist exakt der vom
Nutzer geforderte "konsequente" Einsatz von `frage_nutzer`/`setze_plan`, ohne
neuen Prompt-Text erfinden zu müssen:

```rust
            plan_mode_instruction: if plan_mode || is_task_instruction {
                Some(PLAN_MODE_INSTRUCTION.to_string())
            } else {
                None
            },
```

- [ ] **Step 2: Version hochzählen**

`0.1.200` → `0.1.201`.

- [ ] **Step 3: Kompilieren prüfen**

Run: `cargo test`
Expected: kompiliert, alle Tests grün.

---

### Task 5: Aufgaben-Größe/Wichtige-Kategorien per KI beim ersten Plan-Schritt festlegen

**Files:**
- Modify: `src/agent/runner/mod.rs` (neue Methode `assess_task`, nach `dedupe_and_merge_facts`, vor `ensure_sudo_password` — also zwischen Zeile 972 und 973)
- Modify: `src/agent/runner/mod.rs:1478-1517` (Aktions-Protokoll-Match im `run_inner`-Loop)

**Interfaces:**
- Konsumiert: `self.client.chat_with_tools` (bestehend, wie `summarize`/`dedupe_and_merge_facts`), `FactStore::load`/`save` (Task 1).
- Produziert: aktualisiertes `watch_categories`-Feld in `sessions/facts.json`, von Task 6 (Scanner-Aufruf) gelesen.

- [ ] **Step 1: `assess_task`-Methode schreiben**

Nach `dedupe_and_merge_facts` (Zeile 972, vor `ensure_sudo_password`):

```rust
    /// Einmaliger KI-Aufruf zu Beginn der Plan-Phase (erster `setze_plan`- oder
    /// `frage_nutzer`-Aufruf einer Aufgabe): schätzt Aufgabengröße und legt fest,
    /// welche Art von Information für DIESE Aufgabe wichtig ist. Das Ergebnis
    /// (`watch_categories`) ist die Referenz für den danach rein
    /// embedding-basierten, laufenden Scanner (Task 3/6) — bewusst der EINZIGE
    /// KI-Aufruf in der ganzen laufenden Fakten-Erfassung, nicht pro Runde.
    async fn assess_task(&self, goal: &str) -> Option<Vec<String>> {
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
        let raw = match self.client.chat_with_tools(messages, vec![], None, None).await {
            Ok(resp) => resp.content.unwrap_or_default(),
            Err(e) => {
                warn!("Aufgaben-Einschätzung fehlgeschlagen: {e}");
                return None;
            }
        };
        let cleaned = strip_json_fence(&raw);
        serde_json::from_str::<Vec<String>>(cleaned).ok()
    }
```

- [ ] **Step 2: Beim ersten `setze_plan`/`frage_nutzer`-Erfolg aufrufen**

In `run_inner`, im Match-Block für das Aktions-Protokoll (Zeile 1497-1504),
den bestehenden Arm für `setze_plan`/`frage_nutzer` aufteilen, damit dort ein
lokaler Einmal-Flag geprüft werden kann. Zuerst, bei den lokalen `let mut`-
Variablen zu Beginn von `run_inner` (nahe `let mut other_tool_used = false;`,
Zeile 1127), eine neue Variable ergänzen:

```rust
        // Verhindert, dass assess_task bei jedem weiteren setze_plan/frage_nutzer
        // in derselben Aufgabe erneut läuft — genau EIN KI-Aufruf pro Aufgabe.
        let mut task_assessed = false;
```

Dann den bestehenden Match-Arm (Zeile 1497-1504) aufteilen:

```rust
                    "setze_plan" | "frage_nutzer" if ok => {
                        other_tool_used = true;
                        if !task_assessed && self.is_task_instruction {
                            task_assessed = true;
                            if let Some(goal) = FactStore::load(&self.workspace).goal.clone() {
                                if let Some(categories) = self.assess_task(&goal).await {
                                    let mut store = FactStore::load(&self.workspace);
                                    store.watch_categories = categories;
                                    let _ = store.save(&self.workspace);
                                }
                            }
                        }
                    }
                    "merke_dir" | "erinnere_dich" | "web_search" | "read_url" | "click_link"
                    | "download_image" | "notify" | "klicke_element" | "schreibe_in_feld"
                    | "dbus_call" | "dbus_introspect" | "list_background" | "stop_background"
                    | "lies_anleitung"
                        if ok =>
                    {
                        other_tool_used = true;
                    }
```

- [ ] **Step 3: Version hochzählen**

`0.1.201` → `0.1.202`.

- [ ] **Step 4: Kompilieren prüfen**

Run: `cargo test`
Expected: kompiliert, alle Tests grün.

---

### Task 6: Laufenden Scanner nach jeder Ein-/Ausgabe verdrahten

**Files:**
- Modify: `src/agent/runner/mod.rs:1519-1538` (nach jedem Tool-Ergebnis)
- Modify: `src/agent/runner/mod.rs` (`run_inner`-Einstieg, für die Nutzereingabe selbst)

**Interfaces:**
- Konsumiert: `fact_store::scan_for_facts` (Task 3), `Runner.is_task_instruction` (Task 2), `config.embedding_url()` (bestehend).

- [ ] **Step 1: Nutzereingabe selbst scannen**

Die aktuelle Nutzernachricht wurde in `new()` bereits als `current_user_text`
berechnet, bevor `is_task_instruction` feststand. Direkt NACH dem in Task 2
eingefügten Block (nach `FactStore::reset_for_task`/`save`), den Scan für die
Nutzereingabe selbst anstoßen — als eigene, nicht blockierende Aufgabe, damit
`new()` nicht auf einen weiteren Embedding-Roundtrip wartet, bevor der Task
überhaupt losläuft:

```rust
        if is_task_instruction {
            let api_base = config.embedding_url().to_string();
            let ws = workspace.to_path_buf();
            let text = current_user_text.clone();
            tokio::spawn(async move {
                let store = FactStore::load(&ws);
                let found = crate::agent::fact_store::scan_for_facts(
                    &api_base,
                    &store.watch_categories,
                    &text,
                )
                .await;
                if !found.is_empty() {
                    let mut store = FactStore::load(&ws);
                    store.facts.extend(found);
                    let _ = store.save(&ws);
                }
            });
        }
```

Hinweis: `watch_categories` ist bei der allerersten Nutzereingabe einer
Aufgabe noch leer (wird erst beim ersten `setze_plan`/`frage_nutzer` in Task 5
gesetzt) — `scan_for_facts` liefert dann bewusst eine leere Liste (siehe
Guard-Klausel in Task 3, Step 1). Das ist beabsichtigt: die Erst-Nachricht
selbst wird schon als `goal` gespeichert (Task 2), ein zusätzlicher
Fakten-Fund darin wäre redundant.

- [ ] **Step 2: Jedes Tool-Ergebnis scannen**

In `run_inner`, direkt nach Zeile 1538 (`self.history.commit_tool_result(...)`
für den erfolgreichen Pfad — also nach dem `ToolResult`-Versand und
`commit_tool_result`), einfügen:

```rust
                if self.is_task_instruction && ok {
                    let api_base = self.config.embedding_url().to_string();
                    let ws = self.workspace.clone();
                    let text = result_content_for_scan.clone();
                    tokio::spawn(async move {
                        let store = FactStore::load(&ws);
                        if store.watch_categories.is_empty() {
                            return;
                        }
                        let found = crate::agent::fact_store::scan_for_facts(
                            &api_base,
                            &store.watch_categories,
                            &text,
                        )
                        .await;
                        if !found.is_empty() {
                            let mut store = FactStore::load(&ws);
                            store.facts.extend(found);
                            let _ = store.save(&ws);
                        }
                    });
                }
```

`result_content` wird bei Zeile 1537 per Wert in `commit_tool_result`
verschoben (`result_content` als letztes Argument) — dafür VOR Zeile 1534 eine
Kopie anlegen:

```rust
                let result_content_for_scan = result_content.clone();
```

(direkt vor der bestehenden `let _ = self.tx.send(BackendMsg::ToolResult { ...`
-Zeile 1525 einfügen, da `result_content` dort schon per `.clone()` für
`output` gebraucht wird und ab da feststeht).

- [ ] **Step 3: Version hochzählen**

`0.1.202` → `0.1.203`.

- [ ] **Step 4: Kompilieren prüfen**

Run: `cargo test`
Expected: kompiliert, alle Tests grün. `tokio::spawn` mit `move`-Closures darf
keine `MutexGuard` einfangen — beide Blöcke oben laden/speichern `FactStore`
per eigenständigem `FactStore::load`/`save`-Aufruf INNERHALB des Spawns, nicht
über eine eingefangene Referenz, das umgeht das aus Task 4 der Ursprungs-
Implementierung bekannte `Send`-Problem von vornherein.

---

### Task 7: Fakten-Datei bei Aufgabenabschluss leeren

**Files:**
- Modify: `src/agent/runner/mod.rs:1052-1090` (`finish_task`)

**Interfaces:**
- Konsumiert: `FactStore::clear` (Task 1), `Runner.is_task_instruction` (Task 2).

- [ ] **Step 1: Leeren bei echtem Abschluss**

In `finish_task`, im bestehenden `if !give_up { ... }`-Zweig (Zeile 1085-1088),
VOR dem bestehenden `self.maybe_compact().await;` ergänzen:

```rust
        if !give_up {
            // Aufgabe wirklich abgeschlossen — die währenddessen gesammelten
            // Fakten werden nicht mehr gebraucht (siehe FactStore-Lebenszyklus,
            // Design-Spec Abschnitt G). Nur leeren, wenn diese Aufgabe
            // überhaupt als Aufgabenstellung erkannt wurde — sonst würde ein
            // reiner Frage-Task versehentlich Fakten einer noch laufenden
            // vorigen Aufgabe löschen.
            if self.is_task_instruction {
                let _ = FactStore::clear().save(&self.workspace);
            }
            // Verlauf bei Bedarf verdichten (nach dem Senden, blockiert nicht).
            self.maybe_compact().await;
        }
```

- [ ] **Step 2: Version hochzählen**

`0.1.203` → `0.1.204`.

- [ ] **Step 3: Kompilieren prüfen**

Run: `cargo test`
Expected: kompiliert, alle Tests grün.

---

### Task 8: `maybe_compact()`-Fakten-Hook stilllegen

**Files:**
- Modify: `src/agent/runner/mod.rs:779` (`maybe_compact`)

**Interfaces:**
- Konsumiert: nichts Neues — nur bestehenden Aufruf entfernen.

- [ ] **Step 1: Aufruf stilllegen, Code erhalten**

Zeile 779 (`let facts_updated = self.update_fact_store(&old_turns).await;`)
in `maybe_compact()` ersetzen durch eine feste `false` und einen Kommentar,
der auf die neue laufende Erfassung verweist — `update_fact_store` selbst
bleibt unverändert im Code (wird von `compact_after_give_up()` weiter
genutzt):

```rust
        // Stillgelegt (nicht gelöscht): die laufende, aufgabenbegleitende
        // Fakten-Erfassung (Task 2/5/6 dieses Plans) deckt den Normalfall
        // jetzt ab, bevor überhaupt kompaktiert wird. update_fact_store bleibt
        // als Sicherheitsnetz für compact_after_give_up() bestehen.
        let facts_updated = false;
```

- [ ] **Step 2: Version hochzählen**

`0.1.204` → `0.1.205`.

- [ ] **Step 3: Kompilieren prüfen**

Run: `cargo test`
Expected: kompiliert. `update_fact_store`/`dedupe_and_merge_facts` werden jetzt
nur noch von `compact_after_give_up()` aufgerufen — falls der Compiler das als
ungenutzt meldet, prüfen, ob `compact_after_give_up` tatsächlich unverändert
Zeile 833 behalten hat (darf NICHT mit editiert worden sein).

---

### Task 9: Praxistest in echter Instanz

**Files:** keine Code-Änderung.

- [ ] **Step 1: Installer bauen lassen**

Der Nutzer baut/installiert selbst über `build-installer.sh` (Projekt-
Konvention — kein `cargo build --release` durch den Agenten).

- [ ] **Step 2: Snap-Beispiel real durchspielen**

Reale Aufgabe wie im beobachteten Beispiel geben (z.B. erneut die
Snap-→-apt-Aufgabe oder eine vergleichbare mehrstufige Aufgabe). Währenddessen
`sessions/facts.json` MEHRFACH während der laufenden Aufgabe inspizieren
(`cat <workspace>/sessions/facts.json`), nicht erst danach:

- Direkt nach der ersten Nachricht: `goal` gesetzt, `facts`/`watch_categories`
  leer.
- Nach der ersten `frage_nutzer`/`setze_plan`-Runde: `watch_categories`
  gefüllt.
- Im weiteren Verlauf: `facts` wächst mit thematisch passenden Funden.
- Nach Abschluss der Aufgabe: Datei wieder geleert (`goal: null, facts: []`).

- [ ] **Step 3: Ergebnis mit dem Nutzer besprechen**

Auffälligkeiten (falsch erkannte/nicht erkannte Aufgaben, unpassende
`watch_categories`, verpasste oder falsch zugeordnete Fakten) zurückmelden,
bevor der Branch als abgeschlossen gilt.
