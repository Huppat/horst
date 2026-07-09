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

### Client → Server (Nachrichten senden)

```json
// Chat-Nachricht (Aufgabe stellen)
{"type":"chat","id":"task-1","text":"Schreibe eine Datei test.txt mit dem Inhalt 'Hallo'"}

// Plan-Modus
{"type":"chat","id":"task-2","text":"Plane eine Dateisuche","plan_mode":true}

// Approval (Tool-Anfrage bestätigen)
{"type":"approve","id":"task-1","approved":true}

// Approval ablehnen
{"type":"approve","id":"task-1","approved":false}

// Task abbrechen
{"type":"cancel","id":"task-1"}

// Ping (Verbindung prüfen)
{"type":"ping"}

// Config abfragen
{"type":"get_config"}

// Config speichern
{"type":"save_config","api_key":"DEIN_KEY","model":"qwen/qwen3-235b-a22b","mode":"openrouter","api_base":"https://openrouter.ai/api/v1"}

// Modelle abrufen
{"type":"fetch_models","api_key":"DEIN_KEY"}
```

### Server → Client (Nachrichten empfangen)

```json
// Token-Streaming (jeder gesendete Text-Schnipsel)
{"type":"token","id":"task-1","text":"Sch"}

// Tool-Anfrage (KI will ein Werkzeug ausführen)
{"type":"tool_request","id":"task-1","command":"ls /tmp","reason":"Dateiliste anzeigen"}

// Tool-Ergebnis
{"type":"tool_result","id":"task-1","ok":true,"tool":"run_shell","label":"run_shell","output":"Datei1\nDatei2"}

// Task abgeschlossen
{"type":"done","id":"task-1","text":"Die Datei wurde erstellt."}

// Fehler
{"type":"error","id":"task-1","message":"FEHLER: Datei nicht gefunden"}

// Config-Daten
{"type":"config","api_key":"...","model":"...","mode":"...","api_base":"..."}

// Config gespeichert
{"type":"config_saved"}

// Modell-Liste
{"type":"models","models":[{"name":"qwen/qwen3-235b-a22b","id":"qwen/qwen3-235b-a22b"}]}

// Pong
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
ls -lt /home/hubi/tmp/horst-bg-*.log | head -5
```

## 10. Wichtige Hinweise

- **ID**: Jede Aufgabe bekommt eine eindeutige `id`. Alle Antworten zu einer Aufgabe haben dieselbe ID.
- **Token-Streaming**: `token`-Nachrichten kommen fortlaufend — die KI antwortet live.
- **Tool-Approval**: Bei `tool_request` musst du `approve` senden, bevor das Tool ausgeführt wird.
- **Done**: `done` signalisiert das Ende einer Aufgabe. Danach ist die Antwort final.
- **Error**: `error` mit `ok:false` bedeutet ein Tool-Fehler. Die KI kann darauf reagieren.
- **IPC-Sniffer**: Der beste Weg, Horsts Kommunikation live zu beobachten. Zeigt Tool-Calls, Token-Streaming und Ergebnisse in Echtzeit.
