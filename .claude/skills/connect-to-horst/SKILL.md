---
name: connect-to-horst
description: Verbinde dich mit Horst (dem lokalen Linux-KI-Assistenten in diesem Repo) über seine WebSocket-IPC, um Tasks zu senden, Tool-Calls/Antworten live mitzulesen und das Zusammenspiel von Horst und der angeschlossenen KI zu debuggen oder zu verbessern. Nutze dieses Skill IMMER, wenn im Horst-Repo gearbeitet wird und es um Themen wie IPC, WebSocket, Protokoll, den IPC-Sniffer, Live-Monitoring von Tool-Calls, "was macht Horst gerade", Kommunikation zwischen Horst und dem Modell, Debugging eines laufenden oder hängenden Tasks, oder das Testen einer Änderung an Horst selbst geht — auch wenn der Nutzer nicht explizit "WebSocket" oder "IPC" sagt, sondern z.B. "connecte dich mal mit Horst", "schau dir an, was Horst gerade macht" oder "teste die neue Version".
---

# Mit Horst connecten

Horst ist ein lokaler Linux-KI-Assistent (Rust-Backend + Electron-UI) in diesem Repo. Das
Backend läuft als eigener Prozess und öffnet einen **WebSocket-Server** auf `127.0.0.1` mit
einem dynamischen Port — darüber läuft die gesamte Kommunikation (Chat-Tasks, Tool-Calls,
Token-Streaming, Konfiguration). Als zweiter WebSocket-Client kannst du dich dazuschalten und
live mitlesen, ohne die Electron-UI zu brauchen.

**Warum das wichtig ist:** Horst muss mit vergleichsweise kleinen, lokalen KI-Modellen
zurechtkommen — die machen naturgemäß mehr Fehler als große Cloud-Modelle (Tool-Aufrufe
vortäuschen statt ausführen, Rückfragen ignorieren, Text ins falsche Feld stecken). Horst hat
dafür Reparatur-Mechanismen eingebaut (Retry-Runden, Dialekt-Erkennung), aber die müssen auch
wirklich greifen — sonst kippt eine lange Sitzung irgendwann in Halluzination. Dasselbe
schwache Modell ist zudem dafür zuständig, den Gesprächsverlauf bei Bedarf zusammenzufassen
(Kontext-Kompaktierung) — es kann dabei Details verlieren oder verfälschen. Dein Mitlesen
dient beiden Zwecken: erkennen, wo Horsts Fehlerabfangen greift bzw. nicht greift, und
beurteilen, ob eine Verdichtung wichtige Informationen (Dateinamen, Entscheidungen, offene
Aufgaben) verschluckt hat.

Die **vollständige Protokoll-Referenz** (alle Nachrichtentypen mit Feldern, Beispielcode in
Python/Node.js, Details zu jedem Sonderfall) steht in `docs/howto-connect-horst.md` — das ist
die gepflegte Quelle der Wahrheit, synchron zu `src/ipc.rs`. Lies sie, sobald du mehr als die
Kurzfassung unten brauchst (z.B. ein Feld, das hier nicht erwähnt ist, oder die exakte
JSON-Form einer bestimmten Nachricht).

## Womit du dich verbindest

Es gibt zwei Wege, je nach Situation:

**A) An eine bereits laufende Instanz anhängen** (z.B. die installierte App des Nutzers, oder
eine, die er gerade gestartet hat) — nutze das, wenn der Nutzer *seine* laufende Sitzung
beobachten will:

```bash
ss -tlnp | grep horst
# LISTEN 0 128 127.0.0.1:44489 ... users:(("horst",pid=554826,...))
```

Zwei Treffer? Die installierte Electron-UI hört meist auf einem anderen Port als eine parallel
laufende Dev-Instanz — beide sind gültig, wähle den, den der Nutzer meint.

**B) Eine eigene, isolierte Instanz starten** — nutze das für alles, was NICHT die reale
Sitzung des Nutzers anfassen soll: Protokoll ausprobieren, eine Code-Änderung testen, einen
Task automatisiert durchspielen. Der Gesprächsverlauf landet isoliert in einem Temp-Workspace,
die echte Historie des Nutzers bleibt unberührt:

```bash
rm -rf /tmp/horst-debug-ws && mkdir -p /tmp/horst-debug-ws
HORST_WORKSPACE=/tmp/horst-debug-ws /home/hubi/projekte/horst/target/release/horst > /tmp/horst-debug.log 2>&1 &
sleep 2
grep -oP 'HORST_WS_PORT=\K\d+' /tmp/horst-debug.log
```

Binary fehlt? Erst `cargo build --release` im Repo-Root ausführen. Am Ende der Sitzung den
Prozess beenden (`kill <PID>`) und den Temp-Workspace löschen — nicht als laufenden Hintergrund-
Prozess liegen lassen.

**Nie beide gleichzeitig auf demselben Port ansprechen**, und vor einem neuen Sniffer/Client
immer erst prüfen, ob schon einer läuft (`ps aux | grep ipc-sniffer.py`) — mehrere Clients auf
demselben WebSocket blockieren sich sonst gegenseitig und verursachen stille Fehler.

## Live mitlesen: der IPC-Sniffer

Für reines Beobachten (nicht selbst Tasks senden) ist `tools/ipc-sniffer.py` der schnellste Weg
— ein Python-Skript, das sich als zweiter Client verbindet und Tool-Calls, Token-Streaming,
Retry-Runden und Fehler live anzeigt, plus einen Abschluss-Report zur Kommunikationsqualität
pro Provider/Modell:

```bash
python3 tools/ipc-sniffer.py <PORT>              # Live-Modus
python3 tools/ipc-sniffer.py --report <LOGDATEI>  # Vergleichsreport aus vorherigem Lauf
```

Voraussetzung: `pip3 install websockets`.

## Selbst einen Task senden

Für gezieltes Testen (z.B. "ruft Horst jetzt korrekt `merke_dir` auf?") verbinde dich direkt
per WebSocket und sende `chat`. Minimalbeispiel in Python — für mehr Nachrichtentypen (Tool-
Genehmigung, Rückfragen, Passwort-Anfragen) siehe die volle Referenz:

```python
import asyncio, json, websockets

async def main():
    async with websockets.connect("ws://127.0.0.1:PORT") as ws:
        await ws.send(json.dumps({"type": "chat", "id": "t1", "text": "Was ist 2+2?"}))
        async for raw in ws:
            msg = json.loads(raw)
            if msg.get("id") not in ("t1", None):
                continue  # gehört zu einem anderen Task/globalen Ereignis
            print(msg["type"], msg.get("text", ""))
            if msg["type"] == "done":
                break

asyncio.run(main())
```

Wichtige Nachrichtentypen, auf die du reagieren musst, sonst hängt der Task:
- `tool_request` → `{"type":"approve","id":"t1","approved":true}` senden
- `question_request` → `{"type":"answer","id":"t1","value":"..."}` senden
- `password_request` → `{"type":"password","id":"t1","value":"..."}` senden (im unbeaufsichtigten
  Testlauf besser `cancel` senden statt echter Zugangsdaten)

## Standardmodus beim Live-Mitlesen

Sagt der Nutzer sinngemäß "connecte dich und guck mit" oder "schau, was Horst gerade macht",
gilt ohne weitere Ansage:

- **Gefiltert UND erklärt, nicht roh.** Nur die bedeutsamen Ereignistypen durchreichen
  (`llm_tool_call`, `tool_result`, `round_start`, `compaction_event`, `question_request`,
  `done`, `error` — siehe unten) und zu jedem in eigenen Worten sagen, was es bedeutet
  (z.B. "Retry Stufe 3, das Modell hat wieder nur Text ohne Werkzeug geliefert" statt nur die
  Zeile durchzureichen). Den kompletten Rohstream (inkl. `token`, `chat_echo`) nur zeigen, wenn
  der Nutzer das ausdrücklich verlangt ("ich will den RAW-Stream sehen").
- **Nicht schweigend beobachten.** "Still mitlesen" heißt: keine eigenen Test-Tasks
  reinschicken (siehe unten) — nicht, dass nichts gemeldet wird. Jedes bedeutsame Ereignis kurz
  einordnen, während es passiert, nicht erst am Ende zusammenfassen.
- **Nur beobachten, nichts einspeisen**, solange nicht ausdrücklich nach einem Test gefragt
  wird (siehe Memory `keine-testinstanzen-reflexartig`) — der Nutzer arbeitet an seiner echten
  Sitzung, kein Grund, selbst Tasks zu senden.

Technisch: ein `Monitor` auf die Ausgabedatei des Sniffer-Hintergrundprozesses mit einem
`grep -E --line-buffered` auf die bedeutsamen Zeilen, `persistent: true` für die Dauer der
Sitzung. Beispiel-Filter (an die tatsächlichen Präfixe des jeweiligen Sniffer-Skripts anpassen):

```bash
tail -f -n 0 <sniffer-output> | grep -E --line-buffered \
  "CHAT|TOOL_CALL|TOOL_RESULT|RETRY-RUNDE|KOMPAKTIERUNG|RUECKFRAGE|DONE|ERROR"
```

## Was du im Nachrichtenstrom siehst

Jede Server→Client-Nachricht trägt ein `seq`-Feld (globale, monoton steigende Nummer) zur
zweifelsfreien Reihenfolge-Rekonstruktion. Die wichtigsten Typen für Live-Analyse:

- `chat_echo` — der ursprüngliche Prompt-Text, gespiegelt an alle Clients (auch wenn du ihn
  nicht selbst gesendet hast)
- `llm_tool_call` / `tool_result` — welches Werkzeug die KI aufruft und ob es klappte
- `round_start` mit `reason` (`pending_question` oder `no_tool_used`) — Horsts Runner hat einen
  Retry ausgelöst; der Grund zeigt dir, woran es lag
- `dialect_warning` — das Modell hat sich untypisch verhalten (z.B. Text ins Reasoning-Feld
  statt in die Antwort gesteckt) — ein Hinweis auf Provider-Dialekt-Probleme
- `compaction_event` — der Verlauf wurde verdichtet (`old_summary`/`new_summary` zum Vergleich,
  `folded_turns`, `tokens_before`/`tokens_after`). Prüfe hier gezielt, ob wichtige Details beim
  Zusammenfassen verloren gingen. `failed:true` bedeutet: die Verdichtung schlug fehl, der
  Verlauf wächst ungebremst weiter — das ist eine echte Anomalie, kein normaler Vorgang
- `done` / `error` — Task-Ende

## Rohe Provider-Requests/Responses lesen

Für den exakten Blick auf das, was tatsächlich an den LLM-Provider geschickt/von ihm
zurückgegeben wurde (z.B. um Dialekt-Probleme im rohen JSON zu prüfen, oder um zu sehen, was in
einem gerade laufenden Task bisher passiert ist), reicht ein direktes Lesen der Datei — kein
IPC nötig:

```bash
cat <workspace>/horst_llm_recent.jsonl   # eine JSON-Zeile pro Runde, älteste zuerst
```

Jede Zeile enthält den kompletten Request (Messages, Tools, Parameter) und die Antwort (Text,
Tool-Calls, Usage, `dialect_warning`, Laufzeit) — roh, ungekürzt. Die Datei rotiert selbst bei
~150 KB (älteste Zeilen fallen raus), da die komplette Gesprächshistorie bei jeder Runde neu
mitgeschickt wird und so schon eine einzelne Zeile mehrere hundert KB groß sein kann. Genau
deshalb ist diese Datei auch der Ersatz für einen "Snapshot laufender Tasks bei Neuverbindung"
— statt der Server müsste einen solchen Zustand extra vorhalten und pushen, liest du hier
einfach nach, was zuletzt passiert ist.

## Wann in die volle Referenz schauen

Lies `docs/howto-connect-horst.md`, wenn du:
- die exakte Feldliste einer Nachricht brauchst, die hier nicht ausbuchstabiert ist
- Modelle/Provider konfigurieren willst (`save_config`, `fetch_models`, Blacklist-Verfahren)
- ein Node.js-Beispiel statt Python brauchst
- allgemeine Debugging-Befehle brauchst (Log-Dateien, laufende Prozesse, mehrere Instanzen)

Die Datei ist die gepflegte Quelle — bei Unklarheiten oder wenn sich das Protokoll seit diesem
Skill geändert haben könnte, gilt `src/ipc.rs` (Enums `ElectronMsg`/`BackendMsg`) als
allerletzte Wahrheit.
