#!/usr/bin/env python3
"""IPC-Sniffer v4: Analyse-Tool für die Kommunikationsqualität zwischen Horst
und den angebundenen KI-Modellen/Providern.

Connectet als zweiter WebSocket-Client an Horst, zeigt live an, was passiert,
und aggregiert am Ende (oder per --report) eine Vergleichsstatistik pro
Provider/Modell: Fehlerquote, leere Antworten, Tool-Erfolg, Retry-Häufigkeit.
Ziel: sichtbar machen, welches Modell gut mit Horst harmoniert und welches
nicht — als Entscheidungsgrundlage für Blacklist/Konfiguration.

Nutzung:
    python3 tools/ipc-sniffer.py [PORT]                  Live-Modus
    python3 tools/ipc-sniffer.py --report LOGDATEI        Report aus JSONL bauen
"""

import argparse
import asyncio
import json
import re
import shutil
import sys
import time
from collections import defaultdict
from dataclasses import dataclass, field

import websockets

# ── Konfiguration ───────────────────────────────────────────────────────────
DEFAULT_PORT = 35607
SESSION_LOG = "/tmp/horst-session-log.jsonl"
REPORT_FILE = "/tmp/horst-analysis-report.txt"

ALERT_TIMEOUT = 45          # Sekunden ohne Done/Error → Task gilt als übersehen
WATCHDOG_TICK = 0.2         # Sekunden zwischen Watchdog-Durchläufen
IDLE_FLUSH = 0.5            # Sekunden Token-Stille → Zeilenpuffer zwangsflushen
OVERLOOKED_CHECK_INTERVAL = 5  # Sekunden zwischen Übersehen-Prüfungen

# ── Provider-Erkennung ──────────────────────────────────────────────────────
_PROVIDER_MAP = {
    "api.openai.com":    "OpenAI",
    "api.anthropic.com": "Anthropic",
    "api.groq.com":      "Groq",
    "inclusionai.com":   "inclusionAI",
    "inclusionai.de":    "inclusionAI",
    "127.0.0.1":         "Lokal",
    "localhost":         "Lokal",
    "0.0.0.0":           "Lokal",
    "openrouter.ai":     "OpenRouter",
}

_MODEL_KEYWORDS = {
    "gpt":        "OpenAI",
    "claude":     "Anthropic",
    "groq":       "Groq",
    "inclusion":  "inclusionAI",
    "ling":       "inclusionAI",
    "qwen":       "Lokal",
    "llama":      "Lokal",
    "mistral":    "Lokal",
    "deepseek":   "Lokal",
    "openrouter": "OpenRouter",
}


def detect_provider(data: dict) -> tuple[str, str | None]:
    """Erkennt Provider und Modellname aus einer JSON-Nachricht.
    Returns: (provider_name, model_name|None)
    """
    for field_name in ["url", "endpoint", "api_url", "base_url", "baseUrl"]:
        val = data.get(field_name, "")
        if isinstance(val, str):
            for domain, provider in _PROVIDER_MAP.items():
                if domain in val:
                    return provider, None

    for field_name in ["model", "model_name", "modelName", "provider_model",
                       "local_model", "openrouter_model"]:
        val = data.get(field_name, "")
        if isinstance(val, str) and val:
            for keyword, provider in _MODEL_KEYWORDS.items():
                if keyword in val.lower():
                    return provider, val
            return "Unbekannt", val

    if data.get("type") in ("config", "config_saved"):
        mode = data.get("mode", "")
        if mode == "openrouter":
            return "OpenRouter", data.get("openrouter_model") or None
        if mode == "local":
            return "Lokal", data.get("local_model") or None

    return "Unbekannt", None


# ── Task-Tracker ─────────────────────────────────────────────────────────────
@dataclass
class Task:
    id: str
    # Zeitpunkt der ersten für den Sniffer sichtbaren Nachricht dieser ID —
    # NICHT der tatsächliche Chat-Start: `chat`-Nachrichten laufen nur
    # Client→Server und werden nie über den Broadcast-Kanal gespiegelt (siehe
    # TaskTracker.ensure_task). TTF/Laufzeit sind daher systematisch etwas zu
    # kurz; als reiner Vergleichswert zwischen Modellen bleibt das brauchbar.
    start: float
    chat_text: str = ""
    first_token: float | None = None
    done: float | None = None
    error: float | None = None
    status: str = "running"  # running → done | error | overlooked
    tool_ok: int = 0
    tool_fail: int = 0
    round_starts: int = 0
    provider: str | None = None
    model: str | None = None
    token_chunks: int = 0
    final_text: str = ""
    error_message: str = ""
    last_activity: float = field(default_factory=time.time)


class TaskTracker:
    """Trackt jeden Task von Chat-Start bis Done/Error und erkennt Tasks,
    die übersehen werden (kein Done/Error nach ALERT_TIMEOUT)."""

    def __init__(self, alert_timeout: int = ALERT_TIMEOUT):
        self.tasks: dict[str, Task] = {}
        self.alert_timeout = alert_timeout
        self.session_start = time.time()
        # Zuletzt bekannte Config (aus `config`/`config_saved`-Nachrichten) —
        # Tasks selbst tragen kein Provider/Modell-Feld, das IPC-Protokoll
        # sendet das nur global. Neue Tasks übernehmen diesen Stand als
        # Startwert (siehe ensure_task).
        self.current_provider: str | None = None
        self.current_model: str | None = None

    def set_current_config(self, provider: str, model: str | None) -> None:
        if provider != "Unbekannt":
            self.current_provider = provider
            self.current_model = model

    def on_chat(self, msg_id: str, text: str) -> Task:
        t = self.ensure_task(msg_id)
        t.chat_text = text[:150]
        return t

    def ensure_task(self, msg_id: str) -> Task:
        """Erstellt den Task beim ersten Auftauchen der ID, egal welcher
        Nachrichtentyp zuerst ankommt. Nötig, weil `chat`-Nachrichten nur
        Client→Server laufen und NIE über den Broadcast-Kanal an einen
        zweiten WS-Client (den Sniffer) zurückgesendet werden — der explizite
        Task-Start ist für den Sniffer also grundsätzlich unsichtbar."""
        t = self.tasks.get(msg_id)
        if t is None:
            t = Task(id=msg_id, start=time.time(),
                     provider=self.current_provider, model=self.current_model)
            self.tasks[msg_id] = t
        return t

    def _get(self, msg_id: str) -> Task | None:
        if msg_id == "?":
            return None
        return self.ensure_task(msg_id)

    def set_provider(self, msg_id: str, provider: str, model: str | None) -> None:
        t = self._get(msg_id)
        if t and t.provider is None and provider != "Unbekannt":
            t.provider = provider
            if model:
                t.model = model

    def on_token(self, msg_id: str) -> None:
        t = self._get(msg_id)
        if not t:
            return
        t.token_chunks += 1
        if t.first_token is None:
            t.first_token = time.time()
        t.last_activity = time.time()

    def on_tool_result(self, msg_id: str, ok: bool) -> None:
        t = self._get(msg_id)
        if not t:
            return
        if ok:
            t.tool_ok += 1
        else:
            t.tool_fail += 1
        t.last_activity = time.time()

    def on_round_start(self, msg_id: str) -> None:
        t = self._get(msg_id)
        if t:
            t.round_starts += 1
            t.last_activity = time.time()

    def on_done(self, msg_id: str, text: str) -> None:
        t = self._get(msg_id)
        if not t:
            return
        t.done = time.time()
        t.status = "done"
        t.final_text = text

    def on_error(self, msg_id: str, message: str) -> None:
        t = self._get(msg_id)
        if not t:
            return
        t.error = time.time()
        t.status = "error"
        t.error_message = message

    def check_overlooked(self, now: float | None = None) -> list[Task]:
        if now is None:
            now = time.time()
        overlooked = []
        for t in self.tasks.values():
            if t.status == "running" and (now - t.start) > self.alert_timeout:
                overlooked.append(t)
        return overlooked

    def mark_overlooked(self, t: Task) -> None:
        t.status = "overlooked"


# ── Zeilen-Aggregator ─────────────────────────────────────────────────────────
_SENTENCE_END = re.compile(r"[.!?][\"')\]]*\s")


class LineAggregator:
    """Sammelt Token-Chunks pro Task und gibt vollständige Sätze zurück.
    Flusht nur an echten Satzenden (Satzzeichen + Whitespace im GESAMTEN
    Buffer, nicht am Ende des einzelnen Chunks) — verhindert, dass Zahlen wie
    "48.2" mitten im Chunk-Ende zerhackt werden. Zusätzlich: Idle-Flush nach
    Inaktivität (siehe watchdog) und Zwangs-Flush bei Task-/Round-Wechsel."""

    MAX_BUFFER = 600  # Anti-Runaway: harter Flush, falls nie ein Satzende kommt

    def __init__(self):
        self.buffers: dict[str, str] = {}
        self.last_token_time: dict[str, float] = {}

    def add_token(self, msg_id: str, text: str) -> list[str]:
        self.buffers[msg_id] = self.buffers.get(msg_id, "") + text
        self.last_token_time[msg_id] = time.time()
        return self._extract_complete(msg_id)

    def _extract_complete(self, msg_id: str) -> list[str]:
        buf = self.buffers.get(msg_id, "")
        if not buf:
            return []

        lines = []
        last_cut = 0
        for m in _SENTENCE_END.finditer(buf):
            cut = m.end()
            segment = buf[last_cut:cut].strip()
            if segment:
                lines.append(segment)
            last_cut = cut

        if len(buf) - last_cut > self.MAX_BUFFER:
            segment = buf[last_cut:].strip()
            if segment:
                lines.append(segment)
            last_cut = len(buf)

        self.buffers[msg_id] = buf[last_cut:]
        return lines

    def flush(self, msg_id: str) -> str | None:
        """Erzwingt das Ausgeben des Restpuffers (Task-/Round-Wechsel, Idle)."""
        buf = self.buffers.pop(msg_id, "")
        self.last_token_time.pop(msg_id, None)
        buf = buf.strip()
        return buf if buf else None

    def idle_tasks(self, now: float, idle_after: float = IDLE_FLUSH) -> list[str]:
        return [
            msg_id for msg_id, ts in list(self.last_token_time.items())
            if self.buffers.get(msg_id) and (now - ts) > idle_after
        ]


# ── Session-Logger ──────────────────────────────────────────────────────────
class SessionLogger:
    """Loggt jede Nachricht als JSONL — Grundlage für --report."""

    def __init__(self, path: str = SESSION_LOG):
        self.file = open(path, "a")

    def log(self, data: dict) -> None:
        entry = {"ts": time.time(), **data}
        self.file.write(json.dumps(entry, ensure_ascii=False) + "\n")
        self.file.flush()

    def close(self) -> None:
        self.file.close()


# ── Session-Statistik (Kern der Analyse) ────────────────────────────────────
@dataclass
class ModelStats:
    tasks: int = 0
    errors: int = 0
    empty_responses: int = 0
    tool_ok: int = 0
    tool_fail: int = 0
    round_starts: int = 0
    ttf_sum: float = 0.0
    ttf_count: int = 0

    def key_line(self, key: str) -> str:
        tool_total = self.tool_ok + self.tool_fail
        tool_rate = (self.tool_ok / tool_total * 100) if tool_total else 100.0
        error_rate = (self.errors / self.tasks * 100) if self.tasks else 0.0
        empty_rate = (self.empty_responses / self.tasks * 100) if self.tasks else 0.0
        avg_retries = (self.round_starts / self.tasks) if self.tasks else 0.0
        avg_ttf = (self.ttf_sum / self.ttf_count) if self.ttf_count else None

        parts = [
            f"{key:<28}",
            f"Tasks:{self.tasks:>3}",
            f"Fehler:{error_rate:>5.0f}%",
            f"Leer:{empty_rate:>5.0f}%",
            f"Tools:{tool_rate:>5.0f}%",
            f"Retries/Task:{avg_retries:>4.1f}",
        ]
        if avg_ttf is not None:
            parts.append(f"TTF:{avg_ttf:.1f}s")
        return "  ".join(parts)

    def verdict(self, key: str) -> str:
        tool_total = self.tool_ok + self.tool_fail
        tool_rate = (self.tool_ok / tool_total * 100) if tool_total else 100.0
        error_rate = (self.errors / self.tasks * 100) if self.tasks else 0.0
        empty_rate = (self.empty_responses / self.tasks * 100) if self.tasks else 0.0
        avg_retries = (self.round_starts / self.tasks) if self.tasks else 0.0

        problems = []
        if error_rate > 0:
            problems.append(f"{self.errors}/{self.tasks} Tasks mit Error")
        if empty_rate > 0:
            problems.append(f"{self.empty_responses}/{self.tasks} Tasks mit leerer Antwort trotz Tokens")
        if tool_rate < 90 and tool_total > 0:
            problems.append(f"Tool-Erfolgsquote nur {tool_rate:.0f}%")
        if avg_retries >= 0.5:
            problems.append(f"Ø {avg_retries:.1f} Retry-Runden pro Task")

        if not problems:
            return f"{key}: {self.tasks} Task(s) unauffällig — keine Probleme erkannt."
        return f"{key}: " + "; ".join(problems) + "."


class SessionStats:
    """Aggregiert TaskTracker-Ergebnisse pro Provider/Modell für den Vergleich."""

    def __init__(self):
        self.by_model: dict[str, ModelStats] = defaultdict(ModelStats)

    def record(self, t: Task) -> None:
        if t.status not in ("done", "error", "overlooked"):
            return
        key = f"{t.provider or 'Unbekannt'}/{t.model or '?'}"
        stats = self.by_model[key]
        stats.tasks += 1

        if t.status == "error":
            stats.errors += 1
        elif t.status == "done" and not t.final_text.strip() and t.token_chunks > 0:
            stats.empty_responses += 1

        stats.tool_ok += t.tool_ok
        stats.tool_fail += t.tool_fail
        stats.round_starts += t.round_starts

        if t.first_token:
            stats.ttf_sum += t.first_token - t.start
            stats.ttf_count += 1

    def build_report(self) -> str:
        if not self.by_model:
            return "\nKeine abgeschlossenen Tasks in dieser Sitzung — kein Vergleich möglich.\n"

        lines = ["", "═" * 78, "📊 ANALYSE-REPORT: Kommunikationsqualität pro Provider/Modell", "─" * 78]
        for key, stats in sorted(self.by_model.items()):
            lines.append(stats.key_line(key))
        lines.append("─" * 78)
        lines.append("Fazit:")
        for key, stats in sorted(self.by_model.items()):
            lines.append(f"  • {stats.verdict(key)}")
        lines.append("═" * 78)
        lines.append("")
        return "\n".join(lines)


# ── Terminal-Rendering ───────────────────────────────────────────────────────
_EMOJI = {
    "token":           "🔤",
    "llm_tool_call":   "🔧",
    "tool_result":     "✅",
    "done":            "🏁",
    "error":           "❌",
    "tool_request":    "❓",
    "question_request": "❓",
    "password_request": "🔑",
    "approve":         "👍",
    "chat":            "💬",
    "external_task":   "💬",
    "ping":            "🏓",
    "pong":            "🏓",
    "config":          "⚙️",
    "config_saved":    "💾",
    "models":          "📋",
    "history_cleared": "🗑️",
    "welcome":         "👋",
    "usage":           "📊",
    "skills":          "🎯",
    "gpu_warning":     "⚠️",
    "round_start":     "🚀",
    "cancel":          "⛔",
}


class Renderer:
    """Ein einziger Ausgabestrom (stdout, zeilengepuffert) — keine Aufteilung
    auf stdout/stderr mehr, damit die chronologische Reihenfolge auch beim
    Mitschneiden in eine Datei erhalten bleibt."""

    def __init__(self, terse: bool = False, color: bool = True):
        self.terse = terse
        self.color = color and sys.stdout.isatty()
        try:
            sys.stdout.reconfigure(line_buffering=True)
        except Exception:
            pass

    def _c(self, code: str, text: str) -> str:
        if not self.color:
            return text
        return f"\033[{code}m{text}\033[0m"

    def line(self, msg_id: str, summary: str, detail: str | None = None) -> None:
        print(f"{summary}")
        if detail and not self.terse:
            for dl in detail.splitlines():
                print(f"   {dl}")

    def task_summary(self, t: Task) -> None:
        model_tag = f"[{t.provider or 'Unbekannt'}/{t.model or '?'}]"
        elapsed = (t.done or t.error or time.time()) - t.start
        tool_total = t.tool_ok + t.tool_fail
        empty = t.status == "done" and not t.final_text.strip() and t.token_chunks > 0
        flag = "❌ LEER" if empty else ("❌ ERROR" if t.status == "error" else "✅ OK")
        print(
            f"🏁 {t.id} {model_tag} {flag}  "
            f"{elapsed:.1f}s  Tools:{t.tool_ok}/{tool_total}  Retries:{t.round_starts}"
        )

    def anomaly(self, title: str, detail_lines: list[str]) -> None:
        width = min(shutil.get_terminal_size((100, 20)).columns, 100)
        bar = "▓" * width
        head = self._c("1;91", bar)
        print(f"\n{head}")
        print(self._c("1;91", f"⚠️  {title}"))
        for dl in detail_lines:
            print(f"    {dl}")
        print(f"{head}\n")


# ── Live-Session ─────────────────────────────────────────────────────────────
class LiveSession:
    def __init__(self, renderer: Renderer):
        self.tracker = TaskTracker()
        self.aggregator = LineAggregator()
        self.stats = SessionStats()
        self.logger = SessionLogger()
        self.renderer = renderer
        self.stopped = False

    def handle(self, data: dict) -> None:
        msg_type = data.get("type", "?")
        msg_id = data.get("id", "?")
        self.logger.log(data)

        provider, model = detect_provider(data)
        if msg_type in ("config", "config_saved"):
            self.tracker.set_current_config(provider, model)
        if msg_id in self.tracker.tasks:
            self.tracker.set_provider(msg_id, provider, model)

        handler = getattr(self, f"_on_{msg_type}", None)
        if handler:
            handler(msg_id, data)
        else:
            self._on_other(msg_type, msg_id, data)

    # -- Nachrichtentyp-Handler ------------------------------------------------
    def _on_chat(self, msg_id: str, data: dict) -> None:
        text = data.get("text", "")[:200]
        t = self.tracker.on_chat(msg_id, text)
        provider, model = detect_provider(data)
        self.tracker.set_provider(msg_id, provider, model)
        print(f"\n{'─' * 70}")
        self.renderer.line(msg_id, f"💬 {msg_id}: CHAT-START", f"Text: {text}")
        _ = t

    def _on_token(self, msg_id: str, data: dict) -> None:
        text = data.get("text", "")
        if not text:
            return
        self.tracker.on_token(msg_id)
        for line in self.aggregator.add_token(msg_id, text):
            self.renderer.line(msg_id, f"🔤 {msg_id}: {line}")

    def _on_llm_tool_call(self, msg_id: str, data: dict) -> None:
        tool = data.get("tool", "?")
        args = data.get("arguments", "")
        self.renderer.line(msg_id, f"🔧 {msg_id}: 🔧 {tool}", f"Args: {args[:300]}")

    def _on_tool_result(self, msg_id: str, data: dict) -> None:
        ok = bool(data.get("ok"))
        tool = data.get("tool", "?")
        output = data.get("output", "")[:300]
        self.tracker.on_tool_result(msg_id, ok)
        status = "✅ OK" if ok else "❌ FEHLER"
        self.renderer.line(msg_id, f"✅ {msg_id}: {status} ({tool})", f"Output: {output}" if output else None)

    def _on_round_start(self, msg_id: str, data: dict) -> None:
        for leftover in [self.aggregator.flush(msg_id)]:
            if leftover:
                self.renderer.line(msg_id, f"🔤 {msg_id}: {leftover}")
        self.tracker.on_round_start(msg_id)
        self.renderer.line(msg_id, f"🚀 {msg_id}: Neue Runde (Retry)")

    def _on_done(self, msg_id: str, data: dict) -> None:
        leftover = self.aggregator.flush(msg_id)
        if leftover:
            self.renderer.line(msg_id, f"🔤 {msg_id}: {leftover}")
        text = data.get("text", "")
        self.tracker.on_done(msg_id, text)
        t = self.tracker.tasks.get(msg_id)
        if t:
            self.stats.record(t)
            self.renderer.task_summary(t)

    def _on_error(self, msg_id: str, data: dict) -> None:
        leftover = self.aggregator.flush(msg_id)
        if leftover:
            self.renderer.line(msg_id, f"🔤 {msg_id}: {leftover}")
        message = data.get("message", "")
        self.tracker.on_error(msg_id, message)
        t = self.tracker.tasks.get(msg_id)
        if t:
            self.stats.record(t)
            self.renderer.task_summary(t)
        self.renderer.line(msg_id, f"❌ {msg_id}: ERROR", f"Message: {message[:300]}")

    def _on_usage(self, msg_id: str, data: dict) -> None:
        tokens = data.get("round_tokens", "?")
        self.renderer.line(msg_id, f"📊 {msg_id}: USAGE ({tokens} Tokens)")

    def _on_config(self, msg_id: str, data: dict) -> None:
        mode = data.get("mode", "")
        model = data.get("openrouter_model") if mode == "openrouter" else data.get("local_model")
        self.renderer.line(msg_id, f"⚙️ CONFIG", f"Mode: {mode}  Model: {model}")

    def _on_cancel(self, msg_id: str, data: dict) -> None:
        self.renderer.line(msg_id, f"⛔ {msg_id}: CANCEL")

    def _on_ping(self, msg_id: str, data: dict) -> None:
        pass

    def _on_pong(self, msg_id: str, data: dict) -> None:
        pass

    def _on_welcome(self, msg_id: str, data: dict) -> None:
        text = data.get("message", "") or ""
        self.renderer.line(msg_id, f"👋 WELCOME", text[:200] if text else None)

    def _on_compaction_event(self, msg_id: str, data: dict) -> None:
        folded = data.get("folded_turns", "?")
        before = data.get("tokens_before", "?")
        after = data.get("tokens_after", "?")
        old_summary = data.get("old_summary", "") or "(leer)"
        new_summary = data.get("new_summary", "") or "(leer)"
        failed = data.get("failed", False)

        if failed:
            # Echte Anomalie: das schwache Modell konnte den Verlauf nicht zusammenfassen,
            # der Task wächst also ungebremst weiter — nicht wegscrollbar hervorheben.
            self.renderer.anomaly(
                f"Kontext-Verdichtung FEHLGESCHLAGEN — Verlauf wächst weiter ungebremst",
                [
                    f"Task: {msg_id}",
                    f"Betroffene Turns: {folded}  Tokens: ~{before} (unverändert)",
                    f"Bisherige Zusammenfassung (unverändert): {old_summary[:200]}",
                ],
            )
        else:
            self.renderer.line(
                msg_id,
                f"🗜️  {msg_id}: VERDICHTET  {folded} Turns  ~{before}→{after} Tokens",
                f"Alt: {old_summary[:300]}\nNeu: {new_summary[:300]}",
            )

    def _on_other(self, msg_type: str, msg_id: str, data: dict) -> None:
        emoji = _EMOJI.get(msg_type, "📦")
        self.renderer.line(msg_id, f"{emoji} {msg_id}: {msg_type}", f"Daten: {json.dumps(data, ensure_ascii=False)[:200]}")

    # -- Watchdog ---------------------------------------------------------------
    async def watchdog(self) -> None:
        last_overlooked_check = time.time()
        while not self.stopped:
            await asyncio.sleep(WATCHDOG_TICK)
            now = time.time()

            for msg_id in self.aggregator.idle_tasks(now):
                leftover = self.aggregator.flush(msg_id)
                if leftover:
                    self.renderer.line(msg_id, f"🔤 {msg_id}: {leftover}")

            if now - last_overlooked_check >= OVERLOOKED_CHECK_INTERVAL:
                last_overlooked_check = now
                overlooked = self.tracker.check_overlooked(now)
                for t in overlooked:
                    elapsed = now - t.start
                    self.renderer.anomaly(
                        f"Task übersehen: kein Done/Error seit {elapsed:.0f}s",
                        [
                            f"ID: {t.id}",
                            f"Modell: {t.provider or '?'}/{t.model or '?'}",
                            f"Chat: {t.chat_text[:80]}",
                        ],
                    )

    def close(self) -> None:
        self.stopped = True
        self.logger.close()
        report = self.stats.build_report()
        print(report)
        try:
            with open(REPORT_FILE, "w") as f:
                f.write(report)
            print(f"Report gespeichert: {REPORT_FILE}")
        except OSError as e:
            print(f"Report konnte nicht gespeichert werden: {e}")


# ── Live-Modus ───────────────────────────────────────────────────────────────
async def run_live(port: int, terse: bool, color: bool) -> None:
    uri = f"ws://127.0.0.1:{port}"
    renderer = Renderer(terse=terse, color=color)
    session = LiveSession(renderer)

    print(f"📡 Sniffer v4 connectet auf {uri} ...")

    async with websockets.connect(uri) as ws:
        print("✅ Verbunden. Analyse läuft — Strg+C für Abschluss-Report.")

        watchdog_task = asyncio.create_task(session.watchdog())
        try:
            async for raw_msg in ws:
                try:
                    data = json.loads(raw_msg)
                except json.JSONDecodeError:
                    print(f"\n⚠️  Kein JSON: {raw_msg[:100]}")
                    continue
                session.handle(data)
        finally:
            watchdog_task.cancel()
            try:
                await watchdog_task
            except asyncio.CancelledError:
                pass
            session.close()


# ── Report aus bestehendem Session-Log ──────────────────────────────────────
def build_report_from_log(log_path: str) -> str:
    tracker = TaskTracker()
    stats = SessionStats()

    with open(log_path, "r") as f:
        for raw_line in f:
            raw_line = raw_line.strip()
            if not raw_line:
                continue
            try:
                data = json.loads(raw_line)
            except json.JSONDecodeError:
                continue

            msg_type = data.get("type", "?")
            msg_id = data.get("id", "?")

            provider, model = detect_provider(data)
            if msg_type in ("config", "config_saved"):
                tracker.set_current_config(provider, model)
            if msg_id in tracker.tasks:
                tracker.set_provider(msg_id, provider, model)

            if msg_type == "chat":
                tracker.on_chat(msg_id, data.get("text", ""))
                tracker.set_provider(msg_id, provider, model)
            elif msg_type == "token":
                tracker.on_token(msg_id)
            elif msg_type == "tool_result":
                tracker.on_tool_result(msg_id, bool(data.get("ok")))
            elif msg_type == "round_start":
                tracker.on_round_start(msg_id)
            elif msg_type == "done":
                tracker.on_done(msg_id, data.get("text", ""))
            elif msg_type == "error":
                tracker.on_error(msg_id, data.get("message", ""))

    for t in tracker.tasks.values():
        stats.record(t)

    still_running = [t for t in tracker.tasks.values() if t.status == "running"]
    report = stats.build_report()
    if still_running:
        report += f"\n{len(still_running)} Task(s) im Log ohne Done/Error (evtl. Sitzung noch offen):\n"
        for t in still_running:
            report += f"  • {t.id} ({t.provider or '?'}/{t.model or '?'}): {t.chat_text[:80]}\n"
    return report


# ── CLI ──────────────────────────────────────────────────────────────────────
def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("port", nargs="?", type=int, default=DEFAULT_PORT, help="WebSocket-Port (Live-Modus)")
    parser.add_argument("--report", metavar="LOGDATEI", help="Vergleichs-Report aus bestehendem Session-Log bauen (kein Live-Connect)")
    parser.add_argument("--terse", action="store_true", help="Detailzeilen (Args/Output/Text) unterdrücken")
    parser.add_argument("--no-color", action="store_true", help="Keine ANSI-Farben verwenden")
    args = parser.parse_args()

    if args.report:
        print(build_report_from_log(args.report))
        return

    try:
        asyncio.run(run_live(args.port, terse=args.terse, color=not args.no_color))
    except KeyboardInterrupt:
        print("\n👋 Sniffer beendet.")


if __name__ == "__main__":
    main()
