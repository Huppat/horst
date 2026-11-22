# How-To: Mit Horst connecten

**Skill für lokales Horst-Debugging** — connecte mit einer lokalen Horst-Instanz, um Tool-Calls zu beobachten, Fehler zu analysieren und das Projekt zu verbessern.

Horst startet einen **WebSocket-Server** auf `127.0.0.1` mit einem dynamischen Port.
Das Protokoll ist JSON-basiert und einfach strukturiert.

## 1. Port finden

Horst gibt den Port beim Start als Umgebungsvariable auf stdout aus:

```
HORST_WS_PORT=44489
```

**So findest du den Port laufender Instanzen:**

```bash
# Alle Horst-WebSocket-Ports anzeigen
ss -tlnp | grep horst

# Oder mit lsof:
lsof -i -P -n | grep horst
```

Beispiel-Ausgabe:
```
LISTEN 0 128 127.0.0.1:44489 0.0.0.0:* users:(("horst",pid=554826,fd=9))
LISTEN 0 128 127.0.0.1:35607 0.0.0.0:* users:(("horst",pid=645507,fd=15))
```

**Zwei Instanzen?** Die installierte Electron-UI nutzt meist Port 35607, die Dev-Instanz Port 44489.

## 1.5 KI-Modelle finden und blacklist

### Modelle finden

Horst lädt die verfügbaren Modelle automatisch von OpenRouter:

1. **API-Key setzen**: `{"type":"save_config","api_key":"DEIN_KEY","model":"...", "mode":"openrouter","api_base":"https://openrouter.ai/api/v1"}`
2. **Modelle laden**: `{"type":"fetch_models","api_key":"DEIN_KEY"}`
3. **Antwort**: `{"type":"models","models":[{"name":"...", "id":"..."},...]}`

**Filterung:** Nur Modelle mit `"tools"` in `supported_parameters` werden angezeigt.
**Blacklist:** Modelle, die als unzuverlässig bekannt sind, werden automatisch ausgeblendet.

### Blacklist: Unzuverlässige Modelle

Bestimmte kostenlose Modelle von OpenRouter sind als unzuverlässig bekannt:
- Sie liefern häufig **429-Ratenlimit-Fehler**
- Sie senden **leere Antworten**
- Sie **disconnecten** ständig

Die Blacklist wirkt an **zwei Stellen**:

| Datei | Wirkung |
|-------|---------|
| `src/openrouter.rs` | Filtert Modelle aus der OpenRouter-Dropdown-Liste (nicht sichtbar) |
| `src/api/client.rs` | Verhindert die Nutzung auch bei manueller Eingabe (FEHLER-Meldung) |

**Aktuelle Blacklist:**

| Modell | Grund |
|--------|-------|
| `google/gemma-4-31b-it:free` | Unzuverlässig, leere Antworten |
| `google/gemini-4-26b-a4b-it:free` | Unzuverlässig, leere Antworten |
| `qwen/qwen3-next-80b-a3b-instruct:free` | Unzuverlässig, leere Antworten |
| `meta-llama/llama-3.3-70b-instruct:free` | 429-Ratenlimit (Venice) |
| `qwen/qwen3-coder:free` | 429-Ratenlimit (Venice) |

**Neues Modell blacklist:**

1. **Modell-Name aus Fehlermeldung ablesen** — im IPC-Sniffer oder im LLM-Log:
   ```
   LLM request failed with status 429 Too Many Requests
   "qwen/qwen3-coder:free is temporarily rate-limited upstream"
   ```
2. **In `src/openrouter.rs`** → `BLACKLISTED_FREE_MODELS` eintragen
3. **In `src/api/client.rs`** → `BLACKLISTED_MODELS` eintragen
4. **Version bumpen** (Cargo.toml + electron/package.json)
5. **Bauen und testen**

### Lokaler Modus

Für den lokalen Betrieb wird ein lokaler LLM-Server benötigt:

```bash
# llama.cpp Server starten
./llama-server --model /pfad/zum/model.gguf --port 8082
```

Dann in Horst den Modus auf `"local"` stellen und die URL des lokalen Servers eintragen.

## 2. Live-Ausgabe mit IPC-Sniffer (empfohlen)

Der **IPC-Sniffer** ist ein Python-Script, das als zweiter Client auf den Horst-WebSocket connectet und **alle Nachrichten live anzeigt** — Tool-Calls, Token-Streaming, Tool-Results, Done.

**Voraussetzung:** Python3 + `websockets`-Paket:
```bash
pip3 install websockets
```

**WICHTIG — Vor dem Start: alte Monitore/Shells schließen**

Bevor du einen neuen Sniffer oder Monitor startest, **musst du alle bestehenden prüfen und beenden** — sonst laufen mehrere Clients parallel auf demselben WebSocket, blockieren sich gegenseitig und verursachen stille Fehler (keine Nachrichten, abgebrochene Verbindungen):

```bash
# 1. Prüfen, ob noch alte Sniffer/Python-Prozesse laufen
ps aux | grep "ipc-sniffer.py" | grep -v grep

# 2. Prüfen, ob noch tail -f /tmp/horst-sniffer läuft
ps aux | grep "tail -f /tmp/horst-sniffer" | grep -v grep

# 3. Alles beenden
pkill -f "ipc-sniffer.py"
pkill -f "tail -f /tmp/horst-sniffer"

# 4. Prüfen, ob noch alte WebSocket-Clients auf dem Port lauschen
ss -tlnp | grep horst
```

**Erst wenn Schritt 3 und 4 sauber sind, den neuen Sniffer starten.**

**Starten:**
```bash
python3 tools/ipc-sniffer.py [PORT]
```

**Beispiel:**
```bash
# Port finden
PORT=$(ss -tlnp | grep horst | grep -oP '\d+/\)' | head -1 | tr -d '/)')

# Sniffer starten
python3 tools/ipc-sniffer.py $PORT
```

**Live-Ausgabe (Beispiel):**
```
📊 msg-1783622084126-2: 📊 USAGE (2214 Tokens)
🔧 msg-1783622084126-2: 🔧 edit_file
   Args: {"new":"...", "old":"...", "path":"..."}
✅ msg-1783622084126-2: ❌ FEHLER (edit_file)
   Output: FEHLER: Syntax-Prüfung fehlgeschlagen in ...
📊 msg-1783622084126-2: 📊 USAGE (81 Tokens)
🔧 msg-1783622084126-2: 🔧 read_file
   Args: {"path":"..."}
✅ msg-1783622084126-2: ✅ OK (read_file)
   Output: ...
```

**Emoji-Legende:**
| Emoji | Typ | Bedeutung |
|-------|-----|-----------|
| 🔧 | `llm_tool_call` | KI will ein Werkzeug ausführen |
| 🔤 | `token` | Text-Schnipsel (Streaming) |
| ✅ | `tool_result` | Werkzeug-Ergebnis (✅ OK / ❌ FEHLER) |
| 🏁 | `done` | Task abgeschlossen |
| ❌ | `error` | Fehler |
| 📊 | `usage` | Token-Verbrauch pro Runde |
| 💬 | `chat` | Chat-Nachricht vom Nutzer |
| ❓ | `tool_request` | Tool-Anfrage (Approval nötig) |

**Live-Ausgabe interpretieren:**

1. **📊 USAGE** — Token-Verbrauch. ~2000+ Tokens = KI denkt intensiv nach. ~50-200 = kurze Antwort.
2. **🔧 edit_file / read_file / run_shell** — KI führt ein Werkzeug aus.
3. **✅ OK** — Werkzeug erfolgreich.
4. **❌ FEHLER** — Werkzeug-Fehler. Die KI muss korrigieren.
5. **🔤 (Streaming)** — Jeder Text-Schnipsel. Leere Schnipsel = Rauschen.
6. **🏁 DONE** — Task abgeschlossen.

**Sniffer als Hintergrund-Prozess:**
```bash
python3 tools/ipc-sniffer.py 35607 > /tmp/horst-sniffer.log 2>&1 &
tail -f /tmp/horst-sniffer.log
```

## 3. Connecten mit websocat

[websocat](https://github.com/vi/websocat) ist ein CLI-WebSocket-Client:

```bash
# Connecten
websocat ws://127.0.0.1:44489

# Interaktiver Modus (eingabeaufforderung)
websocat -r ws://127.0.0.1:44489
```

## 4. Protokoll

Quelle der Wahrheit: `src/ipc.rs`, Enums `ElectronMsg` (Client→Server) und `BackendMsg`
(Server→Client). Serde-Tag `"type"` (snake_case), restliche Felder liegen flach im JSON.

### Client → Server (Nachrichten senden)

```json
// Chat-Nachricht (Aufgabe stellen)
{"type":"chat","id":"task-1","text":"Schreibe eine Datei test.txt mit dem Inhalt 'Hallo'"}

// Plan-Modus
{"type":"chat","id":"task-2","text":"Plane eine Dateisuche","plan_mode":true}

// Chat mit erzwungenem Skill (per Dropdown gewählte Anleitung, gilt nur für diesen Task)
{"type":"chat","id":"task-3","text":"...","skill":"planen"}

// Approval (Tool-Anfrage bestätigen)
{"type":"approve","id":"task-1","approved":true}

// Approval ablehnen
{"type":"approve","id":"task-1","approved":false}

// Sudo-Passwort liefern (Antwort auf password_request)
{"type":"password","id":"task-1","value":"geheim"}

// Antwort auf eine Rückfrage liefern (Antwort auf question_request)
{"type":"answer","id":"task-1","value":"Ja"}

// Antwort, wenn KEINE der options passt — das Chat-Fenster hängt seit 0.1.245 an jede
// Auswahl-Frage die letzte Zeile "Nein, etwas anderes" und schickt den dort getippten
// Freitext mit diesem Vorsatz (sagt dem Modell, dass keine seiner Optionen gemeint ist):
{"type":"answer","id":"task-1","value":"Keine der Optionen passt. Stattdessen: mach lieber X ohne Y"}

// Einspruch: Satz mitten in einem laufenden Task einsprechen (seit 0.1.248). Er bricht
// nichts ab — der gerade laufende Schritt läuft zu Ende, der Satz wird danach als echter
// user-Turn in denselben Verlauf eingesetzt und die nächste Modellrunde liest ihn.
// id ist die Task-ID des laufenden Tasks. Läuft zu der id kein Task mehr, wird der Text
// wie eine normale neue Chat-Nachricht behandelt.
{"type":"inject","id":"task-1","text":"Nicht test.txt schreiben, sondern alt/test.txt"}

// Task abbrechen
{"type":"cancel","id":"task-1"}

// Ping (Verbindung prüfen)
{"type":"ping"}

// Config abfragen
{"type":"get_config"}

// Config speichern
{"type":"save_config","mode":"openrouter","local_api_base":"http://127.0.0.1:8080","local_model":"","openrouter_api_key":"DEIN_KEY","openrouter_model":"qwen/qwen3-235b-a22b","temperature":0.7,"top_p":0.6,"top_k":50,"compact_percent":70}

// Modelle abrufen (von OpenRouter)
{"type":"fetch_models","api_key":"DEIN_KEY"}

// Verfügbare Anleitungen (Skills) abrufen
{"type":"get_skills"}

// Gesprächsverlauf löschen
{"type":"clear_history"}

// NVIDIA-Treiber-Setup in sichtbarem Terminal starten (kein KI-Aufruf)
{"type":"run_driver_setup"}
```

### Server → Client (Nachrichten empfangen)

Jede Nachricht trägt zusätzlich ein `seq`-Feld — die Stellung dieser Nachricht im Strom
**deiner** Verbindung (monoton, beginnend bei 1, pro Verbindung unabhängig nummeriert).
Normalerweise rückt sie um genau 1; überspringt das Backend Meldungen für dich, weil dein
Empfang zu langsam war, rückt sie um die Anzahl der Übersprungenen. Eine Lücke in deiner
eigenen Folge bedeutet also: dir fehlen Meldungen, und ihre Größe sagt dir, wie viele.
Vergleichbar über Verbindungen hinweg sind die Nummern nicht. In den Beispielen unten der
Übersicht halber weggelassen.

```json
// Spiegelt eine eingehende chat-Nachricht an ALLE Clients (auch den sendenden) —
// ohne dieses Echo sieht ein zweiter verbundener Client nie den Prompt-Text selbst
{"type":"chat_echo","id":"task-1","text":"Schreibe eine Datei test.txt ..."}

// Eine inject-Einsprache ist jetzt als user-Turn im Verlauf dieses Tasks — gemeldet in
// dem Moment, in dem der Runner sie einsetzt, also NACH dem Schritt, der beim Drücken
// schon lief. Vorher zeigt das Chat-Fenster den Satz als wartende Blase.
{"type":"injected","id":"task-1","text":"Nicht test.txt schreiben, sondern alt/test.txt"}

// Ein Planschritt ist fertig (seit 0.1.249). Die Schritt-Zahlen und -Texte stammen aus
// Horsts eigenem Plan, nicht aus einer Modell-Aussage; `next_text` fehlt, wenn der letzte
// Schritt erledigt ist. `state` ist der Arbeitsstand, den Horst sich in diesem Moment selbst
// fortschreibt — vorher blieb er nur in der Conversation und war einem Client unsichtbar.
{"type":"progress_note","id":"task-1","done_step":2,"done_text":"Datei anlegen","total_steps":5,"next_text":"Test ausführen","state":"Fertig und belegt: ..."}

// Horst stellt die eigene Modell-Anfrage zurück, weil ein FLUX-Lauf den Text-Server für die
// Bildrechnung herunterfährt und gerade kein Modell erreichbar ist, das antworten könnte.
// Gewartet wird, bis der Lauf wirklich fertig ist (die Ansage in `message` ist die vom
// Umschalter berechnete Dauer, kein Abbruchzeitpunkt). `message` nennt die letzte Meldung
// des Umschalters — die UI füllt damit ihre Denk-Leiste. Nur live, nirgends gespeichert.
{"type":"server_wait","id":"task-1","message":"FLUX läuft noch (124 s). Der Umschalter meldet: FLUX meldet \"2/3 images saved\" nach 214s"}

// Token-Streaming (jeder gesendete Text-Schnipsel)
{"type":"token","id":"task-1","text":"Sch"}

// Tool-Call vom LLM (VOR der Genehmigung) — reines Live-Monitoring-Signal,
// unabhängig von tool_request/tool_result
{"type":"llm_tool_call","id":"task-1","tool":"run_shell","arguments":"{\"command\":\"ls /tmp\"}"}

// Tool-Anfrage (KI will ein Werkzeug ausführen, braucht Genehmigung)
{"type":"tool_request","id":"task-1","command":"ls /tmp","reason":"Dateiliste anzeigen"}

// Sudo-Passwort-Anfrage — Antwort per {"type":"password",...} erforderlich,
// sonst hängt der Task
{"type":"password_request","id":"task-1"}

// Rückfrage der KI (z.B. frage_nutzer) — Antwort per {"type":"answer",...}
// erforderlich, sonst hängt der Task. options leer = Freitext erwartet,
// sonst eine der options als value zurückschicken
{"type":"question_request","id":"task-1","question":"Welche Datei meinst du?","options":["a.txt","b.txt"]}

// Tool-Ergebnis
{"type":"tool_result","id":"task-1","ok":true,"tool":"run_shell","label":null,"output":"Datei1\nDatei2"}

// Task abgeschlossen
{"type":"done","id":"task-1","text":"Die Datei wurde erstellt."}

// Task vom Nutzer abgebrochen (auf "cancel" hin; genau eine done-Meldung pro Task)
{"type":"done","id":"task-1","text":"Abgebrochen."}

// Fehler
{"type":"error","id":"task-1","message":"FEHLER: Datei nicht gefunden"}

// Aufgabe kam von außen (z.B. D-Bus SendTask, nicht aus dem Chat-Fenster getippt)
{"type":"external_task","id":"task-1","text":"..."}

// Beginn einer neuen Modell-Runde — Horsts Runner hat einen Retry ausgelöst.
// reason erklärt WARUM: "pending_question" (Antwort auf eine offene Frage kam
// ohne Werkzeug-Aufruf) oder "no_tool_used" (Modell meldete eine erledigte
// Aktion ohne echten Werkzeug-Aufruf, obwohl im Task noch nichts verändert wurde)
{"type":"round_start","id":"task-1","reason":"no_tool_used"}

// Provider-Dialekt-Auffälligkeit erkannt (z.B. Modell steckt Antworttext trotz
// abgeschalteten Reasonings ins reasoning-Feld statt content) — vorher nur als
// Server-Log sichtbar, jetzt zusätzlich über IPC
{"type":"dialect_warning","id":"task-1","detail":"Modellantwort ohne Text/Tool-Calls, aber mit 340 Zeichen Reasoning — Modell ignoriert die Reasoning-Abschaltung"}

// Gesprächsverlauf wurde verdichtet: die ältesten Turns wurden per KI-Aufruf (demselben
// Modell, das Horst bedient!) in die rollierende Zusammenfassung gefaltet. failed:true =
// die Zusammenfassung schlug fehl, der Verlauf blieb unverändert und wächst weiter — dann
// sind tokens_before/tokens_after gleich und new_summary ist leer. Vorher komplett
// unsichtbar; wichtig, um zu beurteilen, ob ein schwaches Modell beim Zusammenfassen
// Details (Dateinamen, Entscheidungen, offene Aufgaben) verloren oder verfälscht hat.
{"type":"compaction_event","id":"task-1","folded_turns":8,"tokens_before":125000,"tokens_after":31000,"old_summary":"...","new_summary":"...","failed":false}

// Token-Verbrauch EINER Modell-Anfrage — pro Anfrage, also pro Runde. round_tokens =
// Ausgabe-Tokens (die UI rastet damit ihre "Schritt"-Anzeige ein), all_tokens = Eingabe +
// Ausgabe (daraus akkumuliert die UI "Gesamt"). side_call:true bei Nebenaufrufen ohne
// Runden-Bezug (Verdichtung, Fakten-Scan, Abschluss-Prüfung) und bei verworfenen
// Retry-Runden — die zählen nur in die Gesamtsumme.
{"type":"usage","id":"task-1","round_tokens":214,"all_tokens":9412,"side_call":false}

// Config-Daten (Antwort auf get_config)
{"type":"config","mode":"local","local_api_base":"http://127.0.0.1:8080","local_model":"","openrouter_api_key":"","openrouter_model":"","temperature":null,"top_p":0.6,"top_k":50,"compact_percent":70}

// Config gespeichert (Antwort auf save_config)
{"type":"config_saved"}

// Gesprächsverlauf gelöscht (Antwort auf clear_history)
{"type":"history_cleared"}

// Modell-Liste (Antwort auf fetch_models)
{"type":"models","models":[{"id":"qwen/qwen3-235b-a22b","name":"...","description":"...","context":"...","group":0,"free":true,"tools":true}]}

// Verfügbare Anleitungen mit Volltext (Antwort auf get_skills)
{"type":"skills","skills":[{"name":"planen","content":"..."}]}

// NVIDIA-Karte ohne brauchbaren Treiber erkannt (best effort, unaufgefordert)
{"type":"gpu_warning","message":"..."}

// Allererster Start nach frischer Installation — UI zeigt Willkommens-Dialog.
// server_found = auf 127.0.0.1:8080 antwortet bereits ein Server
{"type":"welcome","server_found":false}

// Pong (Antwort auf ping)
{"type":"pong"}
```

## 5. Beispiel-Sitzung

```bash
# 1. Port finden
PORT=$(ss -tlnp | grep horst | grep -oP '\d+/\)' | head -1 | tr -d '/)')
echo "Port: $PORT"

# 2. Connecten (interaktiv)
websocat -r ws://127.0.0.1:$PORT

# 3. Im websocat-Prompt:
{"type":"chat","id":"t1","text":"Was ist das aktuelle Datum?"}
# → Siehe Token-Streaming und done-Nachricht

# 4. Ping testen
{"type":"ping"}
# → {"type":"pong"}

# 5. Disconnecten
Ctrl+C
```

## 6. Mit Python connecten

```python
import asyncio
import websockets
import json

async def main():
    async with websockets.connect("ws://127.0.0.1:44489") as ws:
        # Chat-Nachricht senden
        await ws.send(json.dumps({
            "type": "chat",
            "id": "t1",
            "text": "Zähle von 1 bis 3"
        }))

        # Antworten empfangen
        async for msg in ws:
            data = json.loads(msg)
            print(f"Typ: {data['type']}, Text: {data.get('text', '')}")

            if data["type"] == "done":
                break

asyncio.run(main())
```

## 7. Mit Node.js connecten

```javascript
const WebSocket = require('ws');
const ws = new WebSocket('ws://127.0.0.1:44489');

ws.on('open', () => {
    ws.send(JSON.stringify({
        type: 'chat',
        id: 't1',
        text: 'Was ist 2+2?'
    }));
});

ws.on('message', (data) => {
    const msg = JSON.parse(data);
    console.log(`Typ: ${msg.type}`, msg.text || msg.output || '');

    if (msg.type === 'done') {
        ws.close();
    }
});
```

## 8. Mehrere Instanzen

Es können mehrere Horst-Instanzen parallel laufen, jede mit eigenem Port:

```bash
# Instanz 1
HORST_WS_PORT=0 ./target/release/horst &

# Instanz 2
HORST_WS_PORT=0 ./target/release/horst &

# Ports anzeigen
ss -tlnp | grep horst
```

## 9. Debugging

```bash
# Live-Log der Horst-Ausgabe (stdout)
tail -f /proc/$(pgrep -f 'target/release/horst' | head -1)/fd/1

# WebSocket-Verbindungen prüfen
ss -tlnp | grep horst

# Horst-Log-Dateien
ls -lt ~/tmp/horst-bg-*.log | head -5
```

## 10. Wichtige Hinweise

- **ID**: Jede Aufgabe bekommt eine eindeutige `id`. Alle Antworten zu einer Aufgabe haben dieselbe ID.
- **Token-Streaming**: `token`-Nachrichten kommen fortlaufend — die KI antwortet live.
- **Tool-Approval**: Bei `tool_request` musst du `approve` senden, bevor das Tool ausgeführt wird.
- **Passwort-Anfrage**: Bei `password_request` musst du `{"type":"password",...}` senden, sonst hängt der Task (300s Timeout im Runner, danach FEHLER).
- **Rückfrage**: Bei `question_request` musst du `{"type":"answer",...}` senden (einen der `options`-Werte, oder Freitext falls `options` leer ist), sonst hängt der Task ebenso. Eine leere Antwort ist kein Freitext, sondern der Abbruchfall: der Runner meldet sie dem Modell als "Keine Antwort erhalten (Nutzer hat abgebrochen oder Zeitüberschreitung)". Seit 0.1.245 zeigt das Chat-Fenster deshalb in jeder Auswahl-Frage zusätzlich die Zeile "Nein, etwas anderes" (immer die letzte, auch per Zifferntaste erreichbar) und schickt den dort getippten Text als `Keine der Optionen passt. Stattdessen: …` — ein eigener Client sollte genauso antworten, wenn ihm die vorgegebenen `options` nicht passen.
- **Done**: `done` signalisiert das Ende einer Aufgabe. Danach ist die Antwort final.
- **cancel**: `{"type":"cancel","id":...}` bringt genau eine `done`-Meldung mit dem Text `Abgebrochen.` — sofort, ohne auf die laufende Modell-Runde zu warten. Seit 0.1.244 wird der Task dabei nicht mehr an seinem aktuellen Await-Punkt abgewürgt, sondern verlässt über dasselbe Abbruch-Flag die Modell-Runde (der Stream wird verworfen, ein laufender `run_shell`-Kindprozess wird beendet, eine ausstehende Genehmigung/Rückfrage/Passwort-Anfrage wird geschlossen) und schließt normal ab: Denk-Sätze im FactStore, ein assistant-Turn im Verlauf, Token-Meldungen. Ein Client kann danach also noch `usage`-Meldungen für Nebenaufrufe sehen, die erst nach dem `done` fertig wurden. Nur wenn der Task sich 20 s lang nicht abmeldet, wird er hart abgewürgt (Server-Log: "hat den Abbruch … nicht erreicht"). `ClearHistory` würgt weiter hart ab — dort soll der Verlauf gerade nicht neu beschrieben werden.
- **Error**: `error` mit `ok:false` bedeutet ein Tool-Fehler. Die KI kann darauf reagieren.
- **round_start mit Grund**: `round_start` trägt ein `reason`-Feld (`pending_question` oder `no_tool_used`) — ein Client sieht damit nicht nur DASS retryt wurde, sondern WARUM.
- **chat_echo**: Die eingehende `chat`-Nachricht wird zusätzlich als `chat_echo` an ALLE Clients gespiegelt — ein zweiter verbundener Client (Sniffer, Analyse-Tool) sieht damit auch den ursprünglichen Prompt-Text, nicht nur die Antwort-Ereignisse danach.
- **seq**: Stellung der Nachricht im Strom der jeweiligen Verbindung (monoton, pro Verbindung ab 1). Eine Lücke in der eigenen Folge zeigt verlorene Meldungen an, ihre Größe deren Anzahl — seit 0.1.242, davor war der Zähler global und wurde von jeder Verbindung einzeln verbraucht, wodurch Lücken Normalzustand waren und nichts über Verlust aussagten.
- **dialect_warning**: Provider-Dialekt-Auffälligkeiten (z.B. Reasoning-Text landet im falschen Feld) sind jetzt auch über IPC sichtbar, nicht nur im Server-Log.
- **compaction_event**: Jede Kontext-Verdichtung ist jetzt über IPC sichtbar — inklusive alter und neuer Zusammenfassung. Wichtig, weil dieselbe schwache lokale KI, die Horst ohnehin bedient, hier selbst entscheidet, was aus dem Verlauf erhalten bleibt; `failed:true` zeigt, wenn das schiefging und der Verlauf ungebremst weiterwächst.
- **progress_note**: Nach jedem Planschritt, der vorwärts rückt, meldet der Runner den Stand (seit 0.1.249). Der Modell-Aufruf dafür fand schon vorher bei jedem Schritt statt (`refresh_state_summary` in `src/agent/runner/mod.rs`), sein Ergebnis blieb aber ausschließlich in der Conversation stehen — der Nutzer sah von der Arbeit eines langen Tasks nichts, bis der Task endete. Ein Client, der einen zurückgesetzten Plan-Zähler sieht, bekommt keine Meldung: gemeldet wird nur echtes Vorwärtsrücken. Die Nachricht ist nur live, sie wird nirgends gespeichert.
- **Kein Zustand bei Neuverbindung über IPC**: Der Broadcast-Kanal ist weiterhin reines Forward-Only — ein Client, der sich mitten in einem laufenden Task verbindet, bekommt darüber keinen Snapshot gepusht. Das ist bewusst nicht extra gebaut: `horst_llm_recent.jsonl` (siehe nächster Punkt) lässt sich jederzeit direkt lesen und zeigt den aktuellen Stand, ohne dass der Server dafür Zustand vorhalten oder pushen müsste.
- **Rohe Provider-Requests/Responses**: `<workspace>/horst_llm_recent.jsonl` (`src/api/request_debug.rs`) protokolliert JEDE Runde (Erfolg UND Fehler) als eigene JSON-Zeile — kompletter Request-Body (Messages, Tools, Parameter) plus Antwort (Text, Tool-Calls, Usage, dialect_warning, Laufzeit), roh und ungekürzt. Die Datei rotiert selbst: älteste Zeilen fallen raus, sobald sie über ~500 KB wächst, damit sie durchsuchbar bleibt und nicht unbegrenzt wächst (die komplette Historie wird bei jeder Runde neu mitgeschickt — eine Zeile kostet so viel wie der Kontext des Tasks, gemessen ~66 KB bei einem langen Task, es passen also nur wenige Runden hinein). Für den **zeitlichen Ablauf** eines langen Tasks ist stattdessen `horst_llm_delta.jsonl` zuständig (gleiche Ordner, gleiche Zeilenform): pro Runde nur die Nachrichten, die seit der letzten Runde **derselben Aufrufart** dazugekommen sind, plus die Antwort — `modus: "delta"`. Die erste Runde einer Art und jede Runde nach einer Kontext-Verdichtung oder mit anderen Tools wird als `modus: "voll"` geschrieben, damit die Datei ab dort wieder für sich lesbar ist. Weil Deltas nicht die ganze Historie wiederholen, wächst diese Datei linear und passt mit ~5 MB Deckel auch durchgehende Tasks über Stunden vollständig hinein. Zusätzlich weiterhin, unverändert: `horst_llm_request_last_error.json`/`horst_llm_error_last.txt`/`horst_llm_response_last_invalid.txt` als überschriebene "letzter Fehler"-Dateien für den schnellen Blick.
- **IPC-Sniffer**: Der beste Weg, Horsts Kommunikation live zu beobachten. Zeigt Tool-Calls, Token-Streaming und Ergebnisse in Echtzeit. 
