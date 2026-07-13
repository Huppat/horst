# Design: Fakten-Speicher für die Kontext-Kompaktierung

## Kontext

Horst faltet lange Gespräche schon heute über einen KI-Aufruf (`summarize()` in
`src/agent/runner/mod.rs`) in eine einzige, rollierende Prosa-Zusammenfassung
(`Conversation.summary`, persistiert in `<workspace>/sessions/current.json`). Zwei
Schwachstellen davon, live in dieser Sitzung beobachtet:

1. **Verlust durch wiederholtes Zusammenfassen einer Zusammenfassung.** Jede
   Kompaktierung faltet die bisherige Prosa erneut durch dieselbe (oft lokale,
   schwache) KI — Details wie exakte Dateinamen, Versionsnummern oder das
   übergeordnete Projektziel können dabei über mehrere Runden hinweg verwaschen
   oder ganz verloren gehen.
2. **Der Notfall-Pfad verschärft das Problem.** `compact_after_give_up()` faltet
   nach einer aufgegebenen Aufgabe den KOMPLETTEN Verlauf auf einmal (bewusst so
   entworfen, um zu verhindern, dass das Modell seine eigene gescheiterte Antwort
   als Vorlage imitiert) — genau in diesem Moment, wo das Modell "nicht mehr
   weiterwusste", gehen dadurch am meisten Informationen auf einmal verloren.

Ziel: Ein zusätzlicher, robusterer Speicher für die wirklich wichtigen,
stabilen Fakten (Dateien, Entscheidungen, Fehler+Fixes, offene Aufgaben, das
Projektziel) — session-weit in einer eigenen Datei, unabhängig von der
verlustanfälligen Prosa-Zusammenfassung, und nach jeder Kompaktierung wieder
frisch in den Kontext eingespeist.

## A) Neues Modul: `src/agent/fact_store.rs`

```rust
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Fact {
    pub category: String,   // z.B. "Datei", "Entscheidung", "Fehler-Fix", "Offene Aufgabe"
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FactStore {
    /// Übergeordnetes Projekt-/Programmziel — eigenes, geschütztes Feld, kein
    /// Fakt unter vielen. Wird so gut wie nie überschrieben.
    pub goal: Option<String>,
    pub facts: Vec<Fact>,
}
```

- Pfad: `<workspace>/sessions/facts.json` (neben dem bestehenden
  `sessions/current.json`, gleiches Verzeichnis, gleiches Muster).
- `FactStore::load(workspace)` / `FactStore::save(workspace)` analog zu
  `Conversation::load`/`save`.
- `extract_candidates(turns: &[WireMessage]) -> Vec<String>`: regelbasierter
  Scanner über die zu faltenden Turns — erkennt per Muster:
  - Dateipfade (Endungen `.rs .sh .toml .json .md .py .js` etc.)
  - Versionsnummern (`\d+\.\d+\.\d+`)
  - Fehler-Marker ("FEHLER:", "Error:", "Exit-Code", "Xid", o.ä.)
  - Befehlsnamen/Code in Backticks
  - Liefert rohe Kandidaten-Strings, keine Bewertung — die Einordnung
    "wichtig oder nicht" übernimmt der KI-Schritt in Abschnitt B.

## B) Ablauf bei der Kompaktierung

Betrifft `maybe_compact()` UND `compact_after_give_up()` in
`src/agent/runner/mod.rs`, jeweils NACH dem bestehenden, unveränderten
`summarize()`-Aufruf (die Prosa-Zusammenfassung bleibt wie sie ist):

1. `let candidates = fact_store::extract_candidates(&old_turns);`
2. Neue Methode `Runner::dedupe_and_merge_facts(&self, store: &FactStore, candidates: &[String], old_turns: &[WireMessage]) -> Option<FactStore>` —
   **eigener, separater KI-Aufruf** (nicht mit `summarize()` kombiniert, um
   Zeit-/Formatrisiko zu trennen). Prompt sinngemäß:
   > Bekanntes Ziel: {goal}. Bekannte Fakten: {facts als Liste}. Neue Kandidaten
   > aus dem aktuellen Gesprächsabschnitt: {candidates}. Ergänze NUR wirklich
   > neue, wichtige Fakten. Markiere überholte Fakten explizit als erledigt,
   > lösche nie kommentarlos. Aktualisiere `goal` NUR, wenn eine eindeutige,
   > explizite Zielformulierung im Verlauf steht. Antworte als JSON:
   > `{"goal": "...", "facts": [{"category": "...", "text": "..."}]}`.
3. Bei Erfolg: Ergebnis wird in `FactStore` übernommen und sofort per `save()`
   nach `sessions/facts.json` geschrieben.
4. **Best effort:** Schlägt der Aufruf fehl (Timeout, kaputtes JSON) oder liefert
   kein parsbares JSON, bleibt die bestehende Fakten-Datei unverändert. Die
   normale Prosa-Kompaktierung läuft unabhängig davon unverändert weiter — kein
   Abbruch, kein Fehler an den Nutzer.

## C) Wieder-Einspeisung in den Kontext

`ModelHistory::with_history` (`src/agent/history.rs`) lädt zusätzlich zur
bestehenden Summary den `FactStore` und setzt ihn VOR die Zusammenfassung in
den System-Prompt, in fester Reihenfolge:

```
{system_prompt}

Projektziel: {goal}

Bekannte Fakten aus früheren Kompaktierungen (bitte nicht widersprechen):
- [Datei] src/safety.rs erweitert um Session-Replace-Erkennung
- [Fehler-Fix] cmake fand CUDA-Compiler nicht -> PATH-Fix in horsti_nvidia_setup.sh
- [Offen] Repetitions-Loop-Bug noch nicht gefixt

Bisheriger Gesprächskontext (Zusammenfassung früherer Turns):
{summary}
```

Da `with_history` bei jedem Task-Start ohnehin frisch aus der Workspace-Datei
aufgebaut wird, passiert "wieder einlesen nach jeder Kompaktierung" automatisch
mit — kein Sonderfall, kein zusätzlicher Trigger-Pfad nötig.

## D) Fehlerbehandlung & Beobachtbarkeit

- Scheitert `dedupe_and_merge_facts`: Fakten-Datei bleibt unverändert, kein
  Fehler an den Nutzer — rein best effort, analog zum bestehenden
  `failed: true`-Pfad von `summarize()`.
- Bestehendes `BackendMsg::CompactionEvent` bekommt ein neues optionales Feld
  `facts_updated: bool`, damit beim Live-Monitoring (IPC) sichtbar ist, ob
  dieser Schritt bei einer gegebenen Kompaktierung gegriffen hat.
- Kein neuer Fehlerzustand, der den laufenden Task blockieren könnte — die
  gesamte Fakten-Logik ist additiv zur bestehenden Kompaktierung.

## Kritische Dateien
- `src/agent/fact_store.rs` (neu)
- `src/agent/runner/mod.rs` — `maybe_compact()`, `compact_after_give_up()`
  erweitern
- `src/agent/history.rs` — `ModelHistory::with_history()` erweitern
- `src/ipc.rs` — `CompactionEvent` um `facts_updated` erweitern

## Verifikation
- `cargo test` pro Umsetzungsschritt (Projekt-Konvention, siehe
  `[[cargo-check-statt-release-build]]`).
- Isolierte Horst-Instanz (`HORST_WORKSPACE`, siehe Skill `connect-to-horst`):
  eine lange Sitzung mit mehreren erzwungenen Kompaktierungen durchspielen,
  `sessions/facts.json` danach von Hand auf Plausibilität prüfen (Ziel korrekt
  erkannt? Fakten nicht dupliziert? Alte Fakten korrekt als erledigt markiert,
  nicht kommentarlos gelöscht?).
- Danach: echter Praxistest der installierten App durch den Nutzer.
