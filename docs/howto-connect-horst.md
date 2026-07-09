# How-To: Mit Horst connecten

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
```

## 2. Connecten mit websocat

[websocat](https://github.com/vi/websocat) ist ein CLI-WebSocket-Client:

```bash
# Connecten
websocat ws://127.0.0.1:44489

# Interaktiver Modus (eingabeaufforderung)
websocat -r ws://127.0.0.1:44489
```

## 3. Protokoll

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

## 4. Beispiel-Sitzung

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

## 5. Mit Python connecten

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

## 6. Mit Node.js connecten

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

## 7. Mehrere Instanzen

Es können mehrere Horst-Instanzen parallel laufen, jede mit eigenem Port:

```bash
# Instanz 1
HORST_WS_PORT=0 ./target/release/horst &

# Instanz 2
HORST_WS_PORT=0 ./target/release/horst &

# Ports anzeigen
ss -tlnp | grep horst
```

## 8. Debugging

```bash
# Live-Log der Horst-Ausgabe
tail -f /proc/$(pgrep -f 'target/release/horst' | head -1)/fd/1

# WebSocket-Verbindungen prüfen
ss -tlnp | grep horst

# Horst-Log-Dateien
ls -lt /home/hubi/tmp/horst-bg-*.log | head -5
```

## 9. Wichtige Hinweise

- **ID**: Jede Aufgabe bekommt eine eindeutige `id`. Alle Antworten zu einer Aufgabe haben dieselbe ID.
- **Token-Streaming**: `token`-Nachrichten kommen fortlaufend — die KI antwortet live.
- **Tool-Approval**: Bei `tool_request` musst du `approve` senden, bevor das Tool ausgeführt wird.
- **Done**: `done` signalisiert das Ende einer Aufgabe. Danach ist die Antwort final.
- **Error**: `error` mit `ok:false` bedeutet ein Tool-Fehler. Die KI kann darauf reagieren.
