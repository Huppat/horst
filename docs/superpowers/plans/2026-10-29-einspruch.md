# Einspruch (Einsprache während eines laufenden Tasks) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Der Nutzer kann mitten in einem laufenden Task einen Satz einsprechen; er wird an
der Runden-Grenze in denselben Gesprächsverlauf eingesetzt, der Task läuft weiter.

**Architecture:** Eine neue IPC-Nachricht `inject` legt den Text in eine Warteschlange pro
Task-ID (dasselbe Muster wie die bestehenden `approvals`/`questions`-Karten). Der Runner holt
die Warteschlange oben in seiner Runden-Schleife ab, bevor die nächste Modell-Anfrage rausgeht,
trägt den Text als echten user-Turn ein (in die laufende Modell-History **und** in den
persistenten Verlauf) und meldet `injected` an die Oberfläche. Die Oberfläche bekommt einen
Knopf `Einspruch` zwischen Skill-Auswahl und Sende-/Stopp-Knopf.

**Tech Stack:** Rust (bestehendes `src/ipc.rs`, `src/agent/runner/mod.rs`,
`src/agent/history.rs`, `src/conversation.rs`), Electron-Renderer (unverändert: kein
Build-Schritt, `app.js`/`index.html`/`style.css` werden direkt ausgeliefert).

**Spec:** `docs/superpowers/specs/2026-10-29-einsprache-design.md`

## Global Constraints

- **Keine Unit-Tests** (Nutzerregel, gilt auch hier): kein Testfile, kein Test-Harness.
  Verifikation pro Task ist `cargo check` (Rust) bzw. `node --check` (JS) plus der jeweils
  benannte Live-Check, den der Nutzer selbst an seiner laufenden Instanz macht.
- **Kein `cargo build --release`** während der Tasks, außer der Nutzer verlangt ihn.
- **Kein Commit ohne ausdrücklichen Auftrag des Nutzers.** Die Tasks enden deshalb beim
  Compile-Check, nicht beim Commit; Task 5 bündelt das Committen auf Anfrage.
- **Versionzählung:** `Cargo.toml`, `Cargo.lock` und `electron/package.json` auf denselben
  Stand — von 0.1.247 auf **0.1.248**.
- **Kein Rohtext des Denkens auf der Platte** (bestehende Designregel): die Einsprache ist
  Nutzertext, kein Denktext, und wird normal als user-Turn gespeichert.
- **Rohtext der Einsprache bleibt Rohtext** — kein Umschreiben, keine Übersetzung durch Horst.
- **Kein Abbruch** einer laufenden Modell-Anfrage und kein Überspringen eines Werkzeugaufrufs
  (bewusst außerhalb dieser Ausgabe, siehe Spec).
- **Kein neuer Weg von außen:** D-Bus (`crate::dbus_service`) bekommt die Warteschlange nicht.
- **Kommentarstil im Rust-Code:** Deutsch, ASCII ohne Umlaute, Begründung statt Beschreibung —
  wie in `src/agent/runner/mod.rs` üblich.

## Review Focus

- **Der Task endet in genau dem Moment, in dem der Nutzer auf Einspruch drückt.** Erwartung:
  der Text verschwindet nicht; er geht als ganz normale neue Nachricht raus.
- **Der Task wartet gerade auf eine Antwort oder eine Genehmigung** (`frage_nutzer`,
  `tool_request`). Erwartung: die Einsprache wartet braver als alles andere, sie bringt den
  Runner nicht in eine zweite Wartesituation und sie geht nicht verloren.
- **Der Nutzer drückt Einspruch mit leerem oder nur aus Leerzeichen bestehendem Feld.**
  Erwartung: nichts passiert — kein leerer Turn im Verlauf, keine Meldung.
- **Die Oberfläche hält einen Task für aktiv, der längst fertig ist** (versehene
  `currentTaskId`). Erwartung: `inject` auf eine unbekannte Task-ID wird nicht still
  verworfen, sondern als neue Nachricht behandelt.
- **Mehrere Einsprüche vor derselben Runden-Grenze.** Erwartung: alle landen, in der
  Reihenfolge des Drückens, als eigene Turns — keiner überschreibt einen anderen.
- **Das Eingabefeld war bisher während eines laufenden Tasks deaktiviert**
  (`electron/renderer/app.js:827` `setSending`). Erwartung: tippen ist jetzt möglich, ohne
  dass Enter versehentlich einen zweiten Task startet.

---

### Task 1: Protokoll — `inject` und `injected`

**Files:**
- Modify: `src/agent/runner/mod.rs:41-55` (Typ-Alias-Block)
- Modify: `src/ipc.rs:31-79` (`ElectronMsg`), `src/ipc.rs:83-160` (`BackendMsg`)
- Modify: `docs/howto-connect-horst.md` (Protokoll-Referenz, muss mit `src/ipc.rs` synchron bleiben)

**Interfaces:**
- Consumes: nichts.
- Produces:
  - `pub type EinspruchMap = Arc<Mutex<HashMap<String, Vec<String>>>>;` in
    `src/agent/runner/mod.rs` (direkt bei `QuestionMap`, Zeile 51)
  - `ElectronMsg::Inject { id: String, text: String }` — Wire-Form `{"type":"inject","id":"…","text":"…"}`
  - `BackendMsg::Injected { id: String, text: String }` — Wire-Form `{"type":"injected","id":"…","text":"…"}`

- [ ] **Step 1: `EinspruchMap` definieren**

In `src/agent/runner/mod.rs` neben `QuestionMap` (Zeile 51) hinzufügen, mit demselben
Kommentarstil: eine Karte task_id → einsprechende Texte, die der Runner an der Runden-Grenze
abholt.

- [ ] **Step 2: `ElectronMsg::Inject` und `BackendMsg::Injected` ergänzen**

`Inject` direkt nach `Answer` (`src/ipc.rs:44`), `Injected` direkt nach `ChatEcho`
(`src/ipc.rs:88`) — beide mit einem Kommentar, der den Zweck und den Zeitpunkt nennt
(landete an der Runden-Grenze, nicht sofort).

- [ ] **Step 3: Compile-Check**

Run: `cargo check 2>&1 | tail -5`
Expected: die beiden neuen Varianten erzeugen keine Warnung über nicht behandelte Muster in
`src/ipc.rs` — der `match` in `handle_client` ist noch unvollständig, also **erwartet der
Check hier einen Fehler** bei `ElectronMsg::Inject`: `non-exhaustive patterns`. Dieser Fehler
ist der Beleg, dass die neue Nachricht an der Verteilstelle ankommt; Task 2 behandelt ihn.

- [ ] **Step 4: Protokoll-Referenz nachziehen**

In `docs/howto-connect-horst.md` bei den Client→Server-Nachrichten `inject` und bei den
Server→Client-Nachrichten `injected` mit Feldern und einem Satz Timen eintragen.

---

### Task 2: Verteilung — Warteschlange pro Task, Fallback ohne laufenden Task

**Files:**
- Modify: `src/ipc.rs:280-300` (Karten erzeugen), `src/ipc.rs:609-631` (Muster),
  `src/ipc.rs:591-607` (`Chat`-Zweig), `src/ipc.rs:633-710` (`Cancel`-Zweig)
- Modify: `src/ipc.rs:762-778` (`start_chat_task`-Parameter), `src/ipc.rs:805-832`
  (Auto-Rezündung: Karte mitgeben), `src/ipc.rs:834-841` (Aufräumen)

**Interfaces:**
- Consumes: `EinspruchMap`, `ElectronMsg::Inject` aus Task 1.
- Produces: `start_chat_task(…, questions: QuestionMap, einsprueche: EinspruchMap, …)` —
  die neue Position **nach** `questions` in der Parameterliste; alle Aufrufer
  (`src/ipc.rs:600`, `src/ipc.rs:825`, `src/dbus_service.rs` falls dort `start_chat_task`
  aufgerufen wird) bekommen `einsprueche.clone()` an derselben Stelle.

- [ ] **Step 1: Karte anlegen**

In `src/ipc.rs` direkt nach `let questions: QuestionMap = …` (Zeile 286):
`let einsprueche: EinspruchMap = Arc::new(Mutex::new(HashMap::new()));` mit Kommentar, dass
hier die einsprochenen Sätze auf ihren Rundenrand warten.

- [ ] **Step 2: `ElectronMsg::Inject` behandeln**

Direkt nach dem `Answer`-Zweig (`src/ipc.rs:631`). Regeln, in dieser Reihenfolge:
1. `text.trim()` leer → nichts tun.
2. Task-ID nicht in `running_tasks` → `start_chat_task` mit dem Text als normale
   Chat-Nachricht aufrufen (derselbe Aufruf wie im `Chat`-Zweig, `plan_mode: false`,
   `skill: None`, `auto_retry: false`) und vorher `BackendMsg::ChatEcho` senden, damit die
   Oberfläche die Nachricht als eigene Blase sieht.
3. Sonst: Text in `einsprueche.lock().unwrap().entry(id).or_default().push(text)` und
   `BackendMsg::Injected { id, text }` senden — die Oberfläche zeigt damit den wartenden
   Zustand an, der Runner setzt den Turn erst an der Grenze.

- [ ] **Step 3: Karte durchreichen und aufräumen**

`start_chat_task` bekommt `einsprueche: EinspruchMap` nach `questions`. Aufrufer:
`Chat`-Zweig (`src/ipc.rs:600`), Auto-Rezündung (`src/ipc.rs:825`), `D-Bus`-Startpfad
(`src/ipc.rs` `ExternalTask`-Zweig — dort `einsprueche.clone()`, aber ohne Möglichkeit von
außen einzusprechen). Aufräumen im Cleanup-Block (`src/ipc.rs:834-841`):
`einsprueche_cleanup.lock().unwrap().remove(&id_cleanup);` neben den beiden bestehenden
`remove`-Zeilen. `Cancel` (`src/ipc.rs:633`) entfernt den Eintrag ebenfalls — ein Abbruch
soll eine wartende Einsprache nicht in den nächsten Task hinüberretten.

- [ ] **Step 4: Compile-Check**

Run: `cargo check 2>&1 | tail -8`
Expected: durch, außer einem Hinweis, dass `einsprueche` im Runner noch nicht benutzt wird —
der kommt aus Task 3 und ist bis dahin erlaubt.

---

### Task 3: Runner — an der Runden-Grenze einsetzen

**Files:**
- Modify: `src/agent/runner/mod.rs:668-684` (`Runner::new`-Parameter), `:230-260`
  (Feld-Block), `:900-915` (Feldzuweisung), `:1651-1665` (Runden-Grenze)

**Interfaces:**
- Consumes: `EinspruchMap` (Task 1), `ModelHistory::commit_user_nudge(&mut self, content: String)`
  (`src/agent/history.rs:120`), `Conversation::push_user(&mut self, text: &str)`
  (`src/conversation.rs:109`), `BackendMsg::Injected` (Task 1).
- Produces: `Runner::new(…, questions: QuestionMap, einsprueche: EinspruchMap, …)` —
  dieselbe Position wie in `start_chat_task`.

- [ ] **Step 1: Feld und Parameter**

Runner-Feld `einsprueche: EinspruchMap` neben `questions` im Feld-Block (`:230-260`),
Parameter an derselben Stelle in `Runner::new`, Zuweisung im Konstruktor. Kommentar dabei:
die Sätze warten auf den Rundenrand, weil ein laufender Schritt nicht unterbrochen wird.

- [ ] **Step 2: An der Grenze abholen und einsetzen**

In der Runden-Schleife direkt **nach** der bestehenden Abbruch-Prüfung
(`src/agent/runner/mod.rs:1656-1662`) und **vor** `let had_pending_question = …`
(`:1665`):

```rust
let eingesprochen: Vec<String> = self
    .einsprueche
    .lock()
    .unwrap()
    .remove(&self.task_id)
    .unwrap_or_default();
```

Für jeden Text in der Reihenfolge des Einsprechens, in einem Block:

- `self.history.commit_user_nudge(format!("EINSPRUCH DES NUTZERS — mitten in deiner \
  laufenden Aufgabe, keine neue Aufgabe: {text}"))` — Kopfzeile, damit ein schwaches
  lokales Modell den Turn nicht als neue Aufgabe liest (Vorbild: derselbe Mechanismus
  wirkt bei `commit_user_nudge` zuverlässiger als ein System-Prompt-Anhang, siehe
  `src/agent/history.rs:115-119`).
- persistent: `self.conv.lock().unwrap().push_user(&text);` und `let _ = self.conv.lock().unwrap().save();`
  — damit der Turn auch den nächsten Task erreicht.
- `let _ = self.tx.send(BackendMsg::Injected { id: self.task_id.clone(), text });`

- [ ] **Step 3: Compile-Check**

Run: `cargo check 2>&1 | tail -8`
Expected: `Finished` ohne Fehler, ohne `unused`-Warnung zu `einsprueche`.

- [ ] **Step 4: Live-Check (macht der Nutzer)**

Isolierte Instanz in einem Temp-Workspace starten, einen Task schicken, der mehrere Schritte
braucht, und mitten im Task per WebSocket `{"type":"inject","id":"<task-id>","text":"…"}`
senden. Zu sehen: `injected` kommt sofort zurück, der nächste `round_start` danach enthält
den Turn, der Task endet nicht.

---

### Task 4: Oberfläche — Knopf `Einspruch` zwischen Skill-Auswahl und Senden

**Files:**
- Modify: `electron/renderer/index.html:156-167` (`#input-area`)
- Modify: `electron/renderer/app.js:820-834` (`setSending`), `:861-878`
  (`sendMessage`), `:885-890` (Enter im Eingabefeld), `:621-818` (Nachrichten-Switch),
  Knopf-Zuhörer-Block bei `:879-890`
- Modify: `electron/renderer/style.css` (Knopf-Optik, wartende Einsprache)

**Interfaces:**
- Consumes: `ElectronMsg::Inject` (`{type:'inject', id, text}`), `BackendMsg::Injected`
  (`type === 'injected'`) aus Task 1–3; bestehendes `currentTaskId` (`app.js:832`),
  bestehendes `addUserBubble(text)` (`app.js:73`).
- Produces: nichts für spätere Tasks.

- [ ] **Step 1: Knopf ins Eingabefeld setzen**

In `#send-col` **zwischen** `</select>` und `<button id="btn-send">`:
`<button id="btn-einspruch" title="Satz in den laufenden Task einsprechen: er wirkt ab dem nächsten Schritt">Einspruch</button>`

- [ ] **Step 2: Tippen während des Tasks erlauben**

In `setSending(active)`: `input.disabled = true;` aus dem `active`-Zweig entfernen
(`app.js:827`) — ohne das ist Einspruch unmöglich, weil das Feld im Lauf deaktiviert war.
Der Stopp-Knopf bleibt unverändert der `sendBtn`.

- [ ] **Step 3: `sendEinspruch()` und Enter-Umleitung**

Neue Funktion im Sende-Block:

```js
function sendEinspruch() {
    const text = input.value.trim();
    if (!text) return;
    if (!currentTaskId) { sendMessage(); return; }
    input.value = '';
    addUserBubble('Einspruch (wartet bis zum nächsten Schritt): ' + text);
    window.horst.send({ type: 'inject', id: currentTaskId, text });
}
```

Enter im Eingabefeld (`app.js:885-890`): `sendMessage()` ersetzen durch
`if (currentTaskId) sendEinspruch(); else sendMessage();` — sonst startet Enter mitten im
Task einen zweiten Task, obwohl der Nutzer denselben meinte.

- [ ] **Step 4: `injected` in der Oberfläche behandeln**

Im Switch (`app.js:621-818`) ein Fall `case 'injected':` — Blase in den Chat, als Aussage des
Nutzers erkennbar, mit dem Vermerk, dass der Satz jetzt im Verlauf steht:
`addUserBubble('Einspruch im Verlauf: ' + msg.text)` und die Blase per Klasse
`einspruch-uebernommen` markieren. `style.css`: `.message.einspruch-uebernommen` mit eigener
Kante, damit der Unterschied zur normalen Nachricht im Chat zu sehen ist.

- [ ] **Step 5: Syntax-Check**

Run: `node --check electron/renderer/app.js`
Expected: keine Ausgabe.

- [ ] **Step 6: Live-Check (macht der Nutzer)**

In der eigenen Instanz: Task starten, mitten im Task tippen, `Einspruch` drücken. Zu sehen:
wartende Blase, übernahme-Bla se nach dem nächsten Schritt, Horst passt seine weitere Arbeit
sichtbar an, der Task läuft bis zum Ende durch.

---

### Task 5: Versionzählung und Abschluss

**Files:**
- Modify: `Cargo.toml` (Version), `Cargo.lock` (`name = "horst"`-Eintrag),
  `electron/package.json` (Version)

**Interfaces:**
- Consumes: alles Vorherige.
- Produces: eine ausgelieferte Version 0.1.248.

- [ ] **Step 1: drei Stellen auf 0.1.248 zählen**

`Cargo.toml`, `Cargo.lock` (nur der `horst`-Eintrag, nicht die Abhängigkeiten),
`electron/package.json`.

- [ ] **Step 2: Compile-Check der Gesamtheit**

Run: `cargo check 2>&1 | tail -5 && node --check electron/renderer/app.js && echo OK`
Expected: `Finished` und `OK`.

- [ ] **Step 3: Committen nur auf ausdrücklichen Auftrag**

Kein Commit von sich aus. Auf Auftrag: eine Commit-Zeile im Repo-Stil, zum Beispiel
`feat: Einspruch: Satz mitten im laufenden Task einsprechen (0.1.247 → 0.1.248)`, mit
`Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` als letzter Zeile.
