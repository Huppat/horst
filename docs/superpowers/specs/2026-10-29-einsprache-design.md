# Design: Einsprache während eines laufenden Tasks

## Kontext

Der Nutzer sieht mitten in einem Task, dass Horst abdriftet oder eine falsche
Information bekommt, und muss schnell reagieren. Der einzige Weg bisher:
der Sende-Knopf ist im Lauf eines Tasks zum Stopp-Knopf umgeschaltet
(`electron/renderer/app.js:827`), also erst Stopp drücken, dann neu tippen.
Damit endet der Task. Der nächste Task sieht nur den gespeicherten FactStore-Stand
plus die abgeschlossenen Turns — live beobachtet am 28.10.2026: ein neu eingegebener
Task startete mit rund 9 500 Prompt-Tokens, während der laufende Task gleichzeitig
bei etwa 140 000 stand. Die halbe Arbeit des laufenden Tasks war für ihn unsichtbar.

Genau dieser Kontextabriss soll wegfallen.

## Was der Nutzer gesagt hat (nicht meine Annahme)

- Es geht um **Informationseinspritzung**, nicht um Werkzeug-Abbruch: "Erstmal
  nichts abbrechen, nur einfügen."
- Die Einsprache **ersetzt nicht seinen laufenden Auftrag**, sie stellt sich
  daneben: "er soll ja weitermachen, nur auf dem richtigen Weg."
- Sie landet **nach dem aktuellen Schritt**, der Task läuft weiter.
- Sie gilt immer dem Task, **der gerade im Fenster aktiv ist**. Mehrere
  verschiedene Tasks laufen für ihn praktisch nie.
- Er misst den Erfolg daran, **wie Horst danach reagiert** — sichtbares
  Nachjustieren, nicht ein Protokolleintrag.
- Der Knopf heißt **Einspruch** (festgelegt am 29.10.2026).
- Der Anlass ist zeitnah: "Sekunden, bevor er die falsche Datei schreibt."
  Für die erste Ausgabe nimmt er bewusst in Kauf, dass dieser Schritt zu Ende läuft.

## Was die erste Ausgabe tut

Ein Griff statt zwei:

1. Der Text kommt in das **bestehende Eingabefeld**. Kein zweites Feld, kein Notizfeld.
2. Der neue Knopf sitzt in der Knopfreihe **zwischen der Skill-Auswahl
   (`skill-select`, `electron/renderer/index.html:162`) und dem Sende-/Stopp-Knopf**.
3. Die Oberfläche schickt `ElectronMsg::Inject { id, text }` mit der Task-ID des
   im Fenster aktiven Tasks.
4. Der IPC-Handler legt den Text in eine **Warteschlange für diese Task-ID** —
   nach demselben Muster wie `approvals`/`questions`/`passwords`
   (`src/ipc.rs:609-631`): eine gemeinsame Karte, hier `HashMap<String, Vec<String>>`.
5. Der Runner **leert die Warteschlange an der Runden-Grenze**: oben in der
   Runden-Schleife (`src/agent/runner/mod.rs:1651`), direkt neben der bestehenden
   Abbruch-Prüfung und **vor** `chat_with_recovery`. Die Grenze ist genau der Punkt,
   an dem die Werkzeugaufrufe des laufenden Schritts durch sind und die nächste
   Modell-Anfrage noch nicht rausgeht.
6. Jeder Text wird per `Conversation::push_user` (`src/conversation.rs:109`) als
   **echter user-Turn** in den Verlauf eingetragen und bleibt damit erhalten —
   er ist kein flüchtiger Hinweis, der nur eine Anfrage lang mitgeschickt wird.
7. Der Runner meldet `BackendMsg::Injected { id, text }`. Die Oberfläche zeigt die
   Einsprache damit als eigene Blase im Chat und nimmt den Wartezustand zurück.
8. Die nächste Modellrunde liest den Turn in der Verlaufsgeschichte. Der Task endet
   nicht, sein Stand bleibt vollständig.

### Kennzeichnung im Text

Ein lokales Modell muss erkennen, dass dieser Turn **keine neue Aufgabe** ist, sondern
eine Korrektur mitten in der laufenden. Der Turn bekommt deshalb eine Kopfzeile,
sinngemäß: "EINSPRUCH DES NUTZERS — mitten in deiner laufenden Aufgabe, keine neue
Aufgabe: …". Der genaue Wortlaut ist meine Entscheidung und wird im Praxistest nachjustiert.

## Was die erste Ausgabe bewusst nicht tut

- **Nichts abbrechen.** Eine laufende Modell-Anfrage, ein beschlossener Werkzeugaufruf
  und ein laufender Shell-Befehl werden nicht angefasst. Ein Schritt, der schon läuft,
  läuft zu Ende — die Einsprache wirkt erst danach. Der Abbruch-Entwurf (Phasen
  Denken/Werkzeug erkennen und den Schritt noch stoppen) ist ein nachheriger Ausbau.
- **Kein Rückgängigmachen.** Eine schon geschriebene Datei wird nicht zurückgedreht.
- **Kein Sonderpfad für Rückfragen.** Steht der Task gerade und wartet auf eine Antwort
  (`frage_nutzer`), wartet die Einsprache einfach, bis der Schritt vorbei ist.
- **Kein Weg von außen.** D-Bus-Tasks (`ExternalTask`) bekommen keine Einsprache;
  der Knopf ist der Eingang.

## Entscheidungen von mir (korrigierbar)

- **Läuft gerade kein Task**, verhält sich der Knopf wie ein normales Senden.
- **Mehrere Einsprachen vor derselben Grenze** sammeln sich und werden in der
  Reihenfolge als eigene Turns eingesetzt, nicht zu einem Text zusammengeklebt.
- **Kein Sonderstatus bei der Verdichtung.** Die Einsprache ist ein Turn wie jeder
  andere und kann bei einer späteren Kompaktierung in die Zusammenfassung gefaltet
  werden. Dafür muss der Verdichtungsaufruf ihren Text lesen — sie ist ja ein normaler
  Turn, also liest er ihn mit.
- **Fakten-Folge nicht nachrüsten, aber mitnehmen:** der Fakten-Scanner läuft bisher
  nach Nutzereingaben und nach Werkzeugergebnissen. Ob er auch an der Runden-Grenze
  läuft, an der die Einsprache eingesetzt wird, ist ein Punkt für den Plan — wenn ja,
  überlebt die Einsprache als Fakt in spätere Aufgaben, ohne eigenen Mechanismus.
- **Der Name `Einspruch` steht an einer einzigen Stelle** in der Oberfläche (Knopf-
  Beschriftung, IPC-Text der Kopfzeile, Wartemeldung), damit er leicht zu ändern ist.

## Offen

- **Ob eine Einsprache auch dann noch annimmt**, wenn der Task in dem Moment ohnehin
  endet (Antwort ohne Werkzeugaufruf). Vorschlag: dann wird der Text wie eine normale
  neue Nachricht behandelt — das ist dieselbe Regel wie "kein Task läuft".

## Andockpunkte im bestehenden Code

| Stelle | Was dort passiert |
|---|---|
| `src/ipc.rs:31` `ElectronMsg` | neuer Typ `Inject { id, text }` |
| `src/ipc.rs:83` `BackendMsg` | neuer Typ `Injected { id, text }` |
| `src/ipc.rs:609-631` | Muster der Task-Karten (`approvals`/`questions`/`passwords`) |
| `src/agent/runner/mod.rs:1651` | Runden-Grenze: hier wird die Warteschlange geleert |
| `src/agent/runner/mod.rs:2221-2246` | `instruction_parts` pro Runde — Vergleichsfall, **nicht** der Einsprache-Weg |
| `src/conversation.rs:109` `push_user` | Einsatz als echter user-Turn |
| `electron/renderer/index.html:162` | `skill-select` — links vom neuen Knopf |
| `electron/renderer/app.js:827` | `sendBtn` wird im Lauf zum Stopp-Knopf — rechts vom neuen Knopf |

## Kritische Dateien

`src/ipc.rs`, `src/agent/runner/mod.rs`, `electron/renderer/index.html`,
`electron/renderer/app.js`, `electron/renderer/style.css`, `Cargo.toml`, `Cargo.lock`,
`electron/package.json`.

## Verifikation

Konvention im Repo: keine Unit-Tests. `cargo check` und `node --check` als Compile-Check,
danach ein Praxistest in einer echten laufenden Instanz (isolierter Temp-Workspace),
bei dem der Nutzer selbst mitten im Task einspricht und die Reaktion sieht.
