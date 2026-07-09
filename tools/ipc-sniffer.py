#!/usr/bin/env python3
"""IPC-Sniffer: Connectet als zweiter Client zum Horst-WebSocket und zeigt
alle Nachrichten live an — Tool-Calls, Token-Streaming, Tool-Results, Done.

Nutzung: python3 tools/ipc-sniffer.py [PORT]
Default-Port: 35607 (neueste Horst-Instanz)
"""

import asyncio
import websockets
import json
import sys
import signal

async def sniffer(port: int):
    uri = f"ws://127.0.0.1:{port}"
    print(f"📡 Sniffer connectet auf {uri} ...", file=sys.stderr)

    async with websockets.connect(uri) as ws:
        print(f"✅ Verbunden. Warte auf Nachrichten...", file=sys.stderr)

        async for msg in ws:
            try:
                data = json.loads(msg)
            except json.JSONDecodeError:
                print(f"⚠️  Kein JSON: {msg[:100]}", file=sys.stderr)
                continue

            msg_type = data.get("type", "?")
            msg_id = data.get("id", "?")

            # Farb-/Emoji-Kodierung je nach Typ
            emoji = {
                "token": "🔤",
                "llm_tool_call": "🔧",
                "tool_result": "✅",
                "done": "🏁",
                "error": "❌",
                "tool_request": "❓",
                "approve": "👍",
                "chat": "💬",
                "ping": "🏓",
                "pong": "🏓",
                "config": "⚙️",
                "config_saved": "💾",
                "models": "📋",
                "history_cleared": "🗑️",
                "welcome": "👋",
                "usage": "📊",
                "skills": "🎯",
                "gpu_warning": "⚠️",
            }.get(msg_type, "📦")

            # Ausgabe formatiert
            if msg_type == "token":
                text = data.get("text", "")
                if text:
                    print(f"{emoji} {msg_id}: {text}", end="", flush=True)
                continue

            if msg_type == "llm_tool_call":
                tool = data.get("tool", "?")
                args = data.get("arguments", "")
                print(f"\n{emoji} {msg_id}: 🔧 {tool}")
                print(f"   Args: {args[:200]}")
                continue

            if msg_type == "tool_result":
                ok = data.get("ok", "?")
                tool = data.get("tool", "?")
                output = data.get("output", "")[:300]
                status = "✅ OK" if ok else "❌ FEHLER"
                print(f"\n{emoji} {msg_id}: {status} ({tool})")
                print(f"   Output: {output}")
                continue

            if msg_type == "done":
                text = data.get("text", "")[:200]
                print(f"\n{emoji} {msg_id}: 🏁 DONE")
                print(f"   Text: {text}")
                continue

            if msg_type == "error":
                message = data.get("message", "")[:300]
                print(f"\n{emoji} {msg_id}: ❌ ERROR")
                print(f"   Message: {message}")
                continue

            if msg_type == "chat":
                text = data.get("text", "")[:200]
                print(f"\n{emoji} {msg_id}: 💬 CHAT")
                print(f"   Text: {text}")
                continue

            if msg_type == "tool_request":
                command = data.get("command", "?")
                reason = data.get("reason", "?")
                print(f"\n{emoji} {msg_id}: ❓ TOOL_REQUEST")
                print(f"   Command: {command}")
                print(f"   Reason: {reason}")
                continue

            if msg_type == "usage":
                tokens = data.get("round_tokens", "?")
                print(f"\n{emoji} {msg_id}: 📊 USAGE ({tokens} Tokens)")
                continue

            # Alle anderen Typen
            print(f"\n{emoji} {msg_id}: {msg_type} {json.dumps(data)[:200]}")

def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 35607
    try:
        asyncio.run(sniffer(port))
    except KeyboardInterrupt:
        print("\n👋 Sniffer beendet.", file=sys.stderr)

if __name__ == "__main__":
    main()
