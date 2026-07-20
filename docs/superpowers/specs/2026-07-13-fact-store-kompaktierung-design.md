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

**Ziel-Unveränderlichkeit (Verfeinerung nach dem zweiten Praxistest, siehe
Abschnitt I):** Existiert bereits ein `goal` (nicht `null`), wird es NIE durch
eine neue Nachricht überschrieben — nur ein bestätigter Aufgabenabschluss
(Abschnitt G) darf es leeren. Diese Regel selbst braucht KEINEN KI-Aufruf,
sie verzögert also nichts am sofortigen Schreiben: die Prüfung ist ein reiner
`if store.goal.is_none()`-Check vor dem Schreiben.

## B) Horst recherchiert normal weiter

Keine Änderung am eigentlichen Runner-Verhalten in dieser Phase — Horst führt
seine ersten Tool-Aufrufe wie gewohnt aus (z.B. `run_shell: snap list --all`).

## C) Horst nutzt `frage_nutzer`/`setze_plan` weiter unregelmäßig — bewusst kein Ankerpunkt mehr

**Ursprüngliche Fassung (verworfen, siehe Abschnitt I, dritter Fund):** eine
System-Prompt-Anpassung sollte Horst dazu bringen, nach der ersten
Recherche-Runde zuverlässig `frage_nutzer`/`setze_plan` aufzurufen — das
sollte der verlässliche Ankerpunkt für Abschnitt D werden. Live beobachtet:
Horst hält sich nicht zuverlässig daran, sondern handelt teils komplett durch
(Download, Installation) ohne je zu fragen. Ein Mechanismus, der von genau
dieser Art unzuverlässigem Modellverhalten abhängt, ist ungeeignet — das
Ganze Projekt existiert ja, weil solches Verhalten nicht zuverlässig ist.

Die System-Prompt-Anpassung selbst (Plan-Modus automatisch bei erkannter
Aufgabe aktivieren) bleibt bestehen — sie kann die Qualität von Horsts
Vorgehen trotzdem verbessern, ist aber kein Auslöser für irgendetwas mehr.

## D) `assess_task()` läuft SOFORT bei Aufgaben-Erkennung, nicht anker-abhängig

**Neue Fassung:** `watch_categories` werden direkt in `Runner::new`
festgelegt, im selben Moment wie `goal` (Abschnitt A) — unabhängig davon, ob
und wann Horst später `frage_nutzer`/`setze_plan` aufruft. Freie Funktion
(kein Zugriff auf `Self` nötig, `Runner::new` hat zu diesem Zeitpunkt noch
keine Instanz):

```rust
async fn assess_task(client: &LlmClient, goal: &str) -> Option<Vec<String>>
```

Prompt sinngemäß: "Aufgabe: {goal}. Welche Arten von Informationen sind für
diese Aufgabe wichtig und sollten festgehalten werden, wenn sie auftauchen?
Antworte NUR als JSON-Array von kurzen Kategorie-Beschreibungen, maximal 6."
Läuft NUR, wenn ein frisches Ziel gesetzt wird (nicht bei einer Fortsetzung
eines bestehenden Ziels, siehe Ziel-Unveränderlichkeit in Abschnitt A) — pro
Aufgabe also weiterhin genau ein Aufruf, nur zeitlich vorgezogen.

`watch_categories` wird zusammen mit `goal` in `facts.json` abgelegt (Feld,
siehe Abschnitt F) — das ist die Referenz für den laufenden Scanner in
Abschnitt E. Scheitert der Aufruf (Timeout, kaputtes JSON): `watch_categories`
bleibt leer, der laufende Scanner (Abschnitt E) liefert dann bewusst nichts —
best effort, kein Fehler an den Nutzer.

## E) Laufende Prüfung — KI-gestützt statt Embedding-basiert (überarbeitet nach dem zweiten Praxistest, siehe Abschnitt I)

**Ursprüngliche Fassung (verworfen, siehe Abschnitt I):** ein Embedding-Vergleich
gegen `watch_categories` über einen dedizierten Embedding-Server
(`crate::api::embeddings`). Live beobachtet: das setzt Spezial-Hardware/einen
separaten, korrekt konfigurierten Embedding-Server voraus (falscher
Pooling-Typ am Chat-Modell führte zu stillem Totalausfall) — nicht realistisch
für eine breite Nutzerbasis, sondern nur für den Entwickler selbst mit
Zweit-GPU. Verworfen.

**Neue Fassung:** ein echter KI-Aufruf über dasselbe, ohnehin konfigurierte
Chat-Modell (lokal oder OpenRouter) — keine zusätzliche Infrastruktur nötig.
Läuft nach JEDER Nutzereingabe und JEDEM erfolgreichen Tool-Ergebnis einer
erkannten Aufgabe (sobald `watch_categories` gesetzt sind):

```rust
async fn scan_for_facts(
    client: &LlmClient,
    goal: &str,
    watch_categories: &[String],
    text: &str,
) -> Vec<Fact>
```

Prompt sinngemäß: "Ziel: {goal}. Wichtige Kategorien (JSON): {watch_categories}.
Neuer Text: {text}. Enthält dieser Text einen klaren, aufgabenrelevanten Fakt
zu einer dieser Kategorien? Antworte NUR als JSON-Array, leer wenn nichts
zutrifft." Freie Funktion (nicht Methode), weil sie auch aus `Runner::new`
heraus aufgerufen wird, bevor `Self` existiert. Läuft inline (`.await`),
NICHT in einem `tokio::spawn` — es ist ohnehin ein KI-Aufruf wie
`assess_task`/`assess_completion`, kein separater Server-Roundtrip mehr, für
den sich ein Hintergrund-Spawn gelohnt hätte.

Bei Treffer: sofort `Fact { category, text }` an `facts.json` anhängen und
speichern — kein Sammeln, kein Warten auf einen späteren Zeitpunkt. Scheitert
der Aufruf (Timeout, kaputtes JSON): leeres Ergebnis, `facts.json` bleibt
unverändert — best effort, wie bei allen anderen KI-Aufrufen dieses Moduls.

Der regelbasierte Vorfilter (`extract_candidates`) wird hier NICHT mehr
vorgeschaltet — der Nutzer wollte ausdrücklich "jede Eingabe, jeden Fund,
jede Ausgabe" geprüft haben, kein Sparen am Aufruf. `extract_candidates`
bleibt aber bestehen und wird weiterhin von `dedupe_and_merge_facts`
(Notfall-Pfad, `compact_after_give_up()`) genutzt.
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

## G) Aufgabenabschluss (überarbeitet nach dem zweiten Praxistest, siehe Abschnitt I)

**Ursprüngliche Fassung (zu grob, siehe Abschnitt I):** einfaches Leeren bei
jedem `!give_up`-Abschluss eines Runner-Tasks. Live beobachtet: ein Runner-Task
kann mit einer eingebetteten, unstrukturierten Rückfrage enden (Text endet auf
"?", kein `frage_nutzer`) und gilt technisch trotzdem als "erfolgreich
abgeschlossen" — die Aufgabe ist dann aber inhaltlich NICHT fertig.

**Neue Fassung:** Statt blind zu leeren, entscheidet ein KI-Aufruf in
`finish_task()` (NUR im `!give_up`-Zweig, NUR wenn `is_task_instruction` für
diesen Runner-Task zutraf), ob die Aufgabe wirklich fertig ist:

```rust
pub struct CompletionAssessment {
    pub done: bool,
}
```

Prompt sinngemäß: "Ziel: {goal}. Bisher gesammelte Fakten: {facts}. Antwort an
den Nutzer: {done_text}. Ist die Aufgabe damit abgeschlossen, oder wartet sie
auf eine Antwort/Fortsetzung (z.B. weil die Antwort selbst eine offene Frage
enthält)? Antworte als JSON: `{"done": true|false}`."

Bei `done: true` (oder KI-Aufruf schlägt fehl — best effort, gleiche
Fehlerbehandlung wie bei `assess_task`): `FactStore::clear()` wie bisher. Bei
`done: false`: `goal`, `watch_categories` und `facts` bleiben unverändert
stehen, die nächste Nutzernachricht gilt dann als Fortsetzung derselben
Aufgabe (siehe Ziel-Unveränderlichkeit in Abschnitt A).

Bewusst NICHT in Betracht gezogen: eine KI-Abfrage "ist das dieselbe Aufgabe
oder eine neue?" bereits BEIM SCHREIBEN des Ziels (Abschnitt A) — das würde
das sofortige, unverzögerte Schreiben (der ganze Sinn von Abschnitt A)
wieder aufheben, weil dieser KI-Aufruf VOR jeder Recherche laufen müsste.
Die Ziel-Unveränderlichkeit (reiner `if goal.is_none()`-Check, kein KI-Aufruf)
plus die hier beschriebene Abschluss-Prüfung lösen dasselbe Problem, ohne den
Start zu verzögern.

## H) Verhältnis zur bestehenden Kompaktierung (Task 4)

- **`compact_after_give_up()`:** Fakten-Hook bleibt bestehen (unverändert
  aus Task 4) — zusätzliches Sicherheitsnetz für den Notfall-Pfad, in dem am
  meisten auf einmal verloren gehen kann.
- **`maybe_compact()`:** Fakten-Hook wird stillgelegt (Aufruf entfernt oder
  hinter einem toten Zweig belassen), aber NICHT aus dem Code gelöscht — die
  laufende Prüfung aus Abschnitt E deckt den Normalfall jetzt ab, eine
  spätere Reaktivierung soll aber ohne Neubau möglich bleiben.

## I) Zweiter Praxistest (13.07.2026, reale installierte Instanz 0.1.205)

Zwei reale, vom Nutzer selbst über die Electron-UI gesendete Aufgaben haben
zwei konkrete Lücken der ursprünglichen Fassung von Abschnitt G aufgedeckt:

1. **"ja" nach einer eingebetteten Rückfrage.** Horst fragte nach einem
   gefundenen Firefox-Update per reinem Text ("Möchtest du das Update jetzt
   installieren?", kein `frage_nutzer`). Die Antwort "ja" wurde als reine
   Bestätigung eingeordnet (`is_pure_acknowledgment`), `is_task_instruction`
   also `false` — `goal` blieb `null`, obwohl direkt danach echte Arbeit
   (`sudo apt upgrade`) lief. Nicht weiter schlimm für sich (kein
   Informationsverlust, weil vorher nichts Nennenswertes gesammelt worden
   war), aber ein Symptom desselben Grundproblems wie Punkt 2.
2. **Ziel wurde durch eine Folgenachricht überschrieben.** Bei der Aufgabe
   "installiere SVP Smooth Video Project" recherchierte Horst mehrere
   Runden, endete dann aber mit einer eingebetteten Rückfrage (Video-Player,
   Grafikkarte) statt `frage_nutzer` — der Runner-Task galt technisch als
   abgeschlossen, `facts.json` wurde geleert (ursprüngliche Fassung von
   Abschnitt G). Die Nutzer-Antwort mit den gewünschten Details ("Video
   Player möchte ich MPV mit SM Player und VLC...") wurde daraufhin als
   KOMPLETT NEUES, viel engeres Ziel gespeichert — das eigentliche Ziel
   ("SVP installieren") war weg, Horst begann seine Websuche sichtbar von
   vorne.

Punkt 2 ist der schwerwiegendere Fund und direkter Auslöser für die
Überarbeitung von Abschnitt G (KI-gestützte Abschluss-Prüfung) und die
Ziel-Unveränderlichkeit in Abschnitt A.

**Nachtrag nach Fix von Punkt 1/2 (dritter Praxistest, 0.1.207/0.1.208):**
Mit dem Embedding-freien KI-Scanner (Abschnitt E, überarbeitet) fiel auf,
dass eine komplette Aufgabe ("SVP installieren") von Anfang bis zur
Passwort-Eingabe für die Installation durchlief, OHNE dass Horst auch nur
einmal `frage_nutzer`/`setze_plan` aufrief — der in Abschnitt C/D ursprünglich
angenommene "verlässliche Ankerpunkt" trat also gar nicht ein. `watch_categories`
blieben die ganze Zeit leer, der laufende Scanner dadurch komplett inaktiv,
obwohl unterwegs mehrfach konkrete Fakten auftauchten (Version 4.7.305,
Download-URL, Snap/Flatpak-Inkompatibilität). Root Cause: ein KI-Aufruf, der
von zuverlässigem Werkzeug-Nutzungsverhalten eines schwachen lokalen Modells
abhängt, ist strukturell ungeeignet — genau das Problem, das dieses ganze
Projekt kompensieren soll. Fix: Abschnitt C/D überarbeitet, `assess_task()`
läuft jetzt ohne jeden Anker sofort bei der Ziel-Erkennung.

**Offen, bewusst nicht in diesem Rahmen gelöst:** Punkt 1 ("trockenes Ja")
bleibt eine Restlücke. Prinzip für eine spätere Lösung (Mechanismus noch
nicht festgelegt): vor der Verarbeitung einer kurzen/mehrdeutigen Antwort
(z.B. exakt "ja"/"nein"/"ok") in den unmittelbar vorangegangenen Kontext
schauen, ob dort eine offene Frage stand (ähnlich der bestehenden
`had_pending_question`-Prüfung in `run_inner`), um zu klären, worauf sich die
Antwort bezieht, statt sie isoliert zu bewerten. Nicht Teil des aktuellen
Umsetzungsplans.

**Vierter Praxistest (13.07.2026, 0.1.208/0.1.209) — echter Schadensfall
durch offen gebliebenes Ziel:** Der Nutzer brach eine Aufgabe
("SVP-Manager-Absturz beheben") manuell ab und schrieb direkt danach "Ich
habe es eingeschaltet, jetzt funktioniert es." — eine Statusmeldung, dass das
Problem bereits ohne Horsts Zutun gelöst war. `assess_completion()` stufte
Horsts folgende Antwort ("...Möchtest du noch etwas wissen?") als "nicht
fertig" ein, `goal` blieb fälschlich offen. Die NÄCHSTE Nutzernachricht
("nein Ich teste erstmal") wurde daraufhin — weil `goal` noch stand — wieder
in den System-Prompt eingespeist, und Horst begann erneut mit der
Fehlersuche am (laut Nutzer bereits gelösten) Problem, bis hin zu einer
eigenmächtigen, unnötigen Config-Änderung (NVIDIA Optical Flow deaktiviert).

Ein reiner Prompt-/Stichwort-Fix für `assess_completion()` (z.B. "kein
Fragezeichen → automatisch fertig") hätte diesen konkreten Fall NICHT
verhindert, weil Horsts Antwort mit einer Frage endete. Die eigentliche
Lücke: eine Nutzernachricht direkt nach einem manuellen Abbruch ist strukturell
besonders — sie ist oft eine Statusmeldung zur abgebrochenen Aufgabe, aber
das lässt sich nicht zuverlässig aus dem Wortlaut allein erkennen.

**Fix: `was_cancelled`-Marker + gezielte KI-Einordnung mit festen
Antwortoptionen.**
- `FactStore.was_cancelled: bool` — wird in `ElectronMsg::Cancel` (`ipc.rs`)
  über `FactStore::mark_cancelled(workspace)` gesetzt.
- In `Runner::new`: ist der Marker gesetzt, wird die neue Nachricht NICHT über
  die üblichen billigen Klassifikatoren behandelt, sondern per
  `classify_after_cancellation()` — ein KI-Aufruf mit genau drei vorgegebenen
  Antwortoptionen (A: Fortsetzung, B: Problem bereits gelöst, C: komplett neue
  Aufgabe) statt freier Bewertung:
  - **A** oder unklare/fehlgeschlagene Antwort: bestehendes Ziel bleibt
    stehen (sicherste Variante, kein Datenverlust), Marker wird gelöscht.
  - **B**: `FactStore::clear()` — sofort, ohne auf eine spätere
    Abschluss-Prüfung zu warten.
  - **C**: neues Ziel wird gesetzt, `assess_task()` läuft für die neuen
    `watch_categories`.
- Bewusst NICHT als weitere Erweiterung von `assess_completion()` gebaut
  (Prompt-Tuning skaliert nicht), sondern als eigener, strukturell
  begründeter Auslöser — "Abbruch direkt gefolgt von neuer Eingabe" ist ein
  zuverlässig erkennbares Muster, unabhängig vom genauen Wortlaut.

## Kritische Dateien

- `src/agent/fact_store.rs` — `FactStore` (`goal`, `watch_categories`,
  `facts`, `was_cancelled`), `reset_for_task()`, `clear()`, `mark_cancelled()`,
  `extract_candidates()` (weiterhin
  vom Notfall-Pfad genutzt)
- `src/agent/runner/mod.rs` — `Runner::new` (Ziel-Erkennung mit
  Unveränderlichkeits-Check, `was_cancelled`-Sonderbehandlung, sofortiger
  `assess_task()`-Aufruf, Scan der Nutzereingabe), `run_inner` (Scan nach
  jedem Tool-Ergebnis), `finish_task` (KI-gestützte Abschluss-Prüfung statt
  blindem Leeren); freie Funktionen `assess_task`, `scan_for_facts`,
  `classify_after_cancellation` (alle `&LlmClient`-Parameter statt `&self`,
  da teils vor Existenz von `Self` aufgerufen); `maybe_compact()`-Hook
  stillgelegt, `compact_after_give_up()`-Hook unverändert
- `src/ipc.rs` — `ElectronMsg::Cancel`-Handler ruft
  `FactStore::mark_cancelled(&workspace)` auf
- `src/agent/history.rs` — unverändert (Wieder-Einspeisung aus Task 5 bleibt)
- System-Prompt — Anpassung für konsequentere `frage_nutzer`/`setze_plan`-Nutzung
- `src/api/embeddings.rs` — NICHT mehr genutzt vom FactStore (siehe Abschnitt E);
  bleibt unverändert für das bestehende Langzeit-Gedächtnis (`src/memory.rs`)

## Verifikation

- `cargo test` pro Umsetzungsschritt.
- Reale Horst-Instanz: eine Aufgabe wie das Snap-Beispiel durchspielen,
  `sessions/facts.json` WÄHREND der laufenden Aufgabe mehrfach inspizieren
  (nicht erst danach) — Ziel korrekt erkannt, `watch_categories` sinnvoll,
  Fakten laufend ergänzt, Datei nach Abschluss geleert.
- Gezielt die beiden in Abschnitt I gefundenen Fälle nachstellen: (a) eine
  Aufgabe mit eingebetteter Rückfrage (Text endet auf "?", kein
  `frage_nutzer`) gefolgt von einer inhaltsreichen Antwort — `goal` muss
  UNVERÄNDERT bleiben, nicht durch die Antwort ersetzt werden; (b) dieselbe
  Aufgabe bis zum tatsächlichen Ende durchspielen — `facts.json` muss dann
  erst durch die KI-Abschluss-Prüfung geleert werden, nicht vorher.
- Danach: echter Praxistest der installierten App durch den Nutzer.
