# Design: Fakten-Speicher für die Kontext-Kompaktierung

## Kontext

### Ursprüngliche Version (Task 1–5, bereits gebaut)

Horst faltet lange Gespräche über einen KI-Aufruf (`summarize()` in
`src/agent/runner/mod.rs`) in eine einzige, rollierende Prosa-Zusammenfassung
(`Conversation.summary`, persistiert in `<workspace>/sessions/current.json`).
Zwei Schwachstellen davon:

1. **Verlust durch wiederholtes Zusammenfassen einer Zusammenfassung.** Jede
   Kompaktierung faltet die bisherige Prosa erneut durch dieselbe (oft lokale,
   schwache) KI — Details wie exakte Dateinamen, Versionsnummern oder das
   übergeordnete Projektziel können dabei verwaschen oder verloren gehen.
2. **Der Notfall-Pfad verschärft das Problem.** `compact_after_give_up()`
   faltet nach einer aufgegebenen Aufgabe den KOMPLETTEN Verlauf auf einmal —
   genau in diesem Moment gehen am meisten Informationen auf einmal verloren.

Die erste Umsetzung (Task 1–5, Commits `87fd477`..`e34b569`) hat dagegen einen
zusätzlichen, session-weiten Fakten-Speicher gebaut, der NUR bei einer
Kompaktierung befüllt wird.

### Warum das nicht reicht — live beobachtet

Beim ersten echten Praxistest (Aufgabe: Snap-Pakete durch apt-Alternativen
ersetzen) lief die komplette Aufgabe über mehrere Recherche-Runden, eine
Rückfrage und einen Plan — **ohne dass auch nur einmal kompaktiert wurde**.
`sessions/facts.json` blieb die ganze Zeit leer, obwohl unterwegs eindeutig
wichtige, aufgabenrelevante Informationen anfielen (z.B. "Firefox-apt-Paket
ist nur ein Snap-Shim, keine echte Alternative", "mpv hat eine echte
apt-Version 0.41.0", "Brave braucht ein manuelles Repository"). Der
Kompaktierungs-Trigger ist damit als EINZIGER Auslöser zu selten — kurze bis
mittellange Aufgaben (die meisten) profitieren nie davon.

**Konsequenz:** Der Auslöser wird von "nur bei Kompaktierung" auf "laufend
während der Aufgabe" erweitert. Das bestehende `goal`-Feld, die
Wieder-Einspeisung in `ModelHistory` (Task 5) und der regelbasierte
Kandidaten-Scanner (Task 2) bleiben erhalten und werden wiederverwendet — der
Auslöse- und Lebenszyklus-Teil wird neu gebaut.

## Neuer Lebenszyklus: pro Aufgabe statt session-weit

| | Bisher (Task 1–5) | Neu |
|---|---|---|
| Auslöser | nur bei Kompaktierung | Aufgaben-Start + laufend bei jeder Ein-/Ausgabe |
| Geltungsbereich | session-weit, überlebt Aufgabenwechsel | pro Aufgabe |
| Ende | wird nie geleert | bei Aufgabenabschluss geleert/gelöscht |
| Filter | ein KI-Aufruf bei Kompaktierung | billiger Scanner + Embedding-Vergleich, laufend |

## A) Aufgaben-Erkennung (regelbasiert, kein KI-Aufruf)

Neue Funktion in `src/agent/fact_store.rs`, z.B. `is_task_instruction(text:
&str) -> bool`: erkennt anhand von Imperativ-/Befehlsmustern, ob eine
Nutzernachricht eine Aufgabenstellung ist (deutsche Imperativformen,
Befehlsverben wie "installiere", "wechsle", "baue", "richte ein", "lösche",
"füge hinzu", Fragen wie "Wie können wir X loswerden/lösen?" etc.). Rein
wortlisten-/musterbasiert, kein KI-Aufruf — muss zuverlässig UND günstig sein,
da er bei jeder einzelnen Nutzernachricht läuft.

Bei Erkennung: sofort ein minimaler Eintrag ins (bei Bedarf neu angelegte)
`sessions/facts.json` schreiben — `goal` gesetzt auf den erkannten
Aufgabentext. Kein Warten auf irgendein späteres Ereignis.

## B) Horst recherchiert normal weiter

Keine Änderung am eigentlichen Runner-Verhalten in dieser Phase — Horst führt
seine ersten Tool-Aufrufe wie gewohnt aus (z.B. `run_shell: snap list --all`).

## C) Konsequente Plan-/Rückfragen-Phase

Bislang nutzt Horst `frage_nutzer`/`setze_plan` unregelmäßig — mal ja, mal
nein. Das wird über eine System-Prompt-Anpassung verbindlicher gemacht: nach
der ersten Recherche-Runde einer erkannten Aufgabe soll Horst zuverlässig
entweder `frage_nutzer` (bei Unklarheiten/Auswahlmöglichkeiten) oder
`setze_plan` (wenn der Weg klar ist) aufrufen — nicht nur gelegentlich.

Diese Verhaltensänderung ist Voraussetzung für Abschnitt D: sie liefert den
verlässlichen Ankerpunkt, an dem die folgenden KI-Aufrufe ausgelöst werden.

## D) Ein bis zwei KI-Aufrufe zu Beginn der Plan-Phase

Genau an diesem Ankerpunkt (erster `frage_nutzer`- oder `setze_plan`-Aufruf
einer Aufgabe) — NICHT laufend — ist ein KI-Aufruf ausdrücklich erlaubt.
Neue Methode, sinngemäß `Runner::assess_task(&self, goal: &str, context:
&str) -> Option<TaskAssessment>`:

```rust
pub struct TaskAssessment {
    pub scope: TaskScope,           // Small oder Large
    pub watch_categories: Vec<String>, // z.B. ["Paketname+apt-Verfügbarkeit",
                                        //        "Versionsangaben",
                                        //        "Fehlt/nicht verfügbar"]
}

pub enum TaskScope { Small, Large }
```

Prompt sinngemäß: "Aufgabe: {goal}. Bisheriger Verlauf: {context}. Schätze
ein: (a) ist das eine kleine Aufgabe (wenige Schritte) oder eine große
(mehrstufiger Plan)? (b) Welche Arten von Informationen sind für diese
Aufgabe wichtig und sollten festgehalten werden, wenn sie auftauchen?
Antworte als JSON: `{"scope": "small"|"large", "watch_categories":
["...", "..."]}`."

`watch_categories` wird zusammen mit `goal` in `facts.json` abgelegt (neues
Feld, siehe Abschnitt F) — das ist die Referenz für den laufenden Scanner in
Abschnitt E. Scheitert der Aufruf (Timeout, kaputtes JSON): `watch_categories`
bleibt leer, der laufende Scanner arbeitet dann nur mit dem bestehenden
regelbasierten Kandidaten-Scanner (Abschnitt E, Schritt 1) ohne
Embedding-Filter — best effort, kein Fehler an den Nutzer.

## E) Laufende, günstige Prüfung (kein KI-Aufruf mehr)

Läuft ab jetzt nach JEDER weiteren Nutzereingabe und JEDEM Tool-Ergebnis,
bevor der nächste Schritt beginnt:

1. **Vorfilter (Task 2, wiederverwendet):** `extract_candidates()` scannt den
   neuen Text nach Dateipfaden, Versionsnummern, Fehler-Markern,
   Code-in-Backticks — liefert rohe Kandidatensätze.
2. **Embedding-Vergleich gegen `watch_categories`:** für jeden Kandidatensatz
   und für den vollen neuen Text wird über die bestehende
   `crate::api::embeddings::embed()`/`cosine()`-Infrastruktur (siehe
   `src/api/embeddings.rs`, bereits produktiv im Langzeit-Gedächtnis
   verwendet) die Ähnlichkeit zu jeder `watch_category` berechnet. Über einem
   Schwellwert (Startwert `0.55`, wie bei `Memory::recall_semantic`) gilt der
   Fund als wichtig.
3. **Speichern bei Treffer:** sofort `Fact { category, text }` an
   `facts.json` anhängen und speichern — kein Sammeln, kein Warten auf einen
   späteren Zeitpunkt.
4. Kein Embedding-Server erreichbar (OpenRouter-Modus, Server ohne
   `--embeddings`): `embed()` liefert bereits heute `None` — der Scanner
   degradiert dann auf reinen Vorfilter-Treffer (Schritt 1 ohne Schritt 2),
   analog zum bestehenden Verhalten von `Memory`.

## F) `FactStore`-Struktur (erweitert gegenüber Task 1)

```rust
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FactStore {
    pub goal: Option<String>,
    #[serde(default)]
    pub watch_categories: Vec<String>,
    pub facts: Vec<Fact>,
}
```

## G) Aufgabenabschluss

Wenn eine Aufgabe vollständig abgeschlossen ist (das bestehende
Task-Ende-Signal, das der Runner heute schon an den Client sendet — `done`),
wird `sessions/facts.json` geleert (leerer `FactStore`, nicht die Datei
löschen — gleiches Muster wie bei `Conversation`). Die Fakten dieser Aufgabe
werden nicht mehr gebraucht, sobald sie erledigt ist.

## H) Verhältnis zur bestehenden Kompaktierung (Task 4)

- **`compact_after_give_up()`:** Fakten-Hook bleibt bestehen (unverändert
  aus Task 4) — zusätzliches Sicherheitsnetz für den Notfall-Pfad, in dem am
  meisten auf einmal verloren gehen kann.
- **`maybe_compact()`:** Fakten-Hook wird stillgelegt (Aufruf entfernt oder
  hinter einem toten Zweig belassen), aber NICHT aus dem Code gelöscht — die
  laufende Prüfung aus Abschnitt E deckt den Normalfall jetzt ab, eine
  spätere Reaktivierung soll aber ohne Neubau möglich bleiben.

## Kritische Dateien

- `src/agent/fact_store.rs` — `is_task_instruction()`, `TaskAssessment`,
  `watch_categories`-Feld, laufende Prüf-Funktion
- `src/agent/runner/mod.rs` — neuer Aufruf-Ort bei erkannter Aufgabe, bei
  jedem `frage_nutzer`/`setze_plan`-Erstaufruf, bei jedem
  Nutzereingang/Tool-Ergebnis, bei Task-Abschluss; `maybe_compact()`-Hook
  stilllegen, `compact_after_give_up()`-Hook unverändert lassen
- `src/agent/history.rs` — unverändert (Wieder-Einspeisung aus Task 5 bleibt)
- System-Prompt — Anpassung für konsequentere `frage_nutzer`/`setze_plan`-Nutzung
- `src/api/embeddings.rs` — wiederverwendet, keine Änderung nötig

## Verifikation

- `cargo test` pro Umsetzungsschritt.
- Reale Horst-Instanz: eine Aufgabe wie das Snap-Beispiel durchspielen,
  `sessions/facts.json` WÄHREND der laufenden Aufgabe mehrfach inspizieren
  (nicht erst danach) — Ziel korrekt erkannt, `watch_categories` sinnvoll,
  Fakten laufend ergänzt, Datei nach Abschluss geleert.
- Danach: echter Praxistest der installierten App durch den Nutzer.
