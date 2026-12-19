#!/usr/bin/env python3
"""Horst-Mitschnitt — klemmt sich zwischen Horst und die Engine und zeigt, WAS GENAU ans
Modell geht, bevor es dort ankommt.

Horst schickt jede Modell-Anfrage an HORST_API_BASE (src/main.rs:113 — die Umgebungsvariable
gewinnt vor der gespeicherten Adresse, und electron/main.js:99 gibt sie an das Backend
weiter). Dieser Dienst hängt dazwischen: er liest die Anfrage, zeigt sie vollständig, hält an
(Standard), leitet sie weiter und zeigt dann die zusammengesetzte Antwort.

An Engine, Konfiguration oder Oberfläche wird nichts geändert. Gestartet wird Horst mit
    HORST_API_BASE=http://127.0.0.1:8099 horsti
und der Dienst läuft auf 8099 mit --ziel http://127.0.0.1:8080.

Wichtig: Denktext (reasoning_content) wird auf dem Bildschirm gezeigt, aber in KEINE Datei
geschrieben — in den Mitschrift-Dateien steht nur seine Zeichenzahl. Das ist die bestehende
Regel in Horst (src/agent/runner/mod.rs, record_reasoning), und dieser Mitschnitt darf ihr
nicht zuwiderlaufen.

Aufruf:
    python3 mitschnitt.py [--port 8099] [--ziel http://127.0.0.1:8080]
                          [--durch] [--kurz] [--mitschrift ORDNER]
                          [--beispiel DATEI] [--nr EINER]

    --durch      nicht anhalten, alles durchlaufen lassen (Standard: Anhalte-Modus)
    --kurz       nur Zahlen und Köpfe statt Volltext (Standard: Volltext)
    --beispiel   eine gespeicherte Anfrage (Zeile aus sessions/horst_llm_delta.jsonl)
                 durch dieselbe Anzeige jagen und beenden — ohne jedes Netzwerk
"""

import argparse
import http.client
import http.server
import json
import os
import subprocess
import sys
import threading
import time
import urllib.parse

# Die Kürzungs-Notizen, die Horsts Kontextreiniger hinterlässt (src/agent/context_janitor.rs).
KUERZUNGS_MARKE = {
    "_gekuerzt": "entkleideter Werkzeug-Aufruf (Regel D)",
    "älteres Werkzeug-Ergebnis": "geköpftes Werkzeug-Ergebnis (Regel C)",
    "gekürzt: identischer": "doppelles Ergebnis ersetzt (Regel B)",
    "großer Binär-/Bild-Inhalt": "Binärblock entfernt (Regel A)",
}

FARBEN = {
    "titel": "\033[1m",
    "system": "\033[96m",
    "user": "\033[93m",
    "assistant": "\033[95m",
    "tool": "\033[92m",
    "warn": "\033[91m",
    "zahl": "\033[90m",
    "ende": "\033[0m",
}


def farbe(text, art):
    if not sys.stdout.isatty():
        return text
    return f"{FARBEN.get(art, '')}{text}{FARBEN['ende']}"


def zeichen(text):
    return len(text) if isinstance(text, str) else len(str(text))


def inhalt_von(nachricht):
    """Der Text einer Nachricht, wie er ins Modell geht (tool_calls zählen mit)."""
    teile = []
    inhalt = nachricht.get("content")
    if isinstance(inhalt, str):
        teile.append(inhalt)
    elif isinstance(inhalt, list):
        for block in inhalt:
            if isinstance(block, dict):
                if block.get("type") == "text":
                    teile.append(block.get("text", ""))
                else:
                    teile.append(f"[{block.get('type', 'block')}: {len(json.dumps(block))} Zeichen]")
    for aufruf in nachricht.get("tool_calls") or []:
        funktion = aufruf.get("function", {})
        argument = funktion.get("arguments", "")
        if not isinstance(argument, str):
            argument = json.dumps(argument, ensure_ascii=False)
        teile.append(f"WERKZEUG-AUFRUF {funktion.get('name', '?')}: {argument}")
    return "\n".join(teile)


def denktext_kurzel(nachricht):
    text = nachricht.get("reasoning_content")
    return len(text) if isinstance(text, str) else 0


class Mitschnitt:
    """Zustand über einen Lauf hinweg: vorige Anfrage (für den Vergleich), Zähler, Ausgaben."""

    def __init__(self, optionen):
        self.optionen = optionen
        self.volltext = not optionen.kurz
        self.anhalten = optionen.schritt_modus
        self.sperre = threading.Lock()
        self.nummer = 0
        self.vorige = None  # (Rollen, Liste der Inhalts-Hashes) der vorigen Anfrage
        self.ordner = optionen.mitschrift
        os.makedirs(self.ordner, exist_ok=True)
        self.befund_datei = optionen.befunde or os.path.join(self.ordner, "BEFUNDE.md")
        if not os.path.exists(self.befund_datei):
            with open(self.befund_datei, "w", encoding="utf-8") as datei:
                datei.write("# Befunde aus dem Horst-Mitschnitt\n"
                            "\n"
                            "Jede Zeile: wo im Prompt es steht, was dort steht, was geändert werden\n"
                            "soll. Diese Liste ist die Arbeitsgrundlage für die Prompt-Änderung.\n")
        self.startzeit = {}

    # ── Anfragen ───────────────────────────────────────────────────────────────

    def anfrage(self, daten):
        with self.sperre:
            self.nummer += 1
            nr = self.nummer
            nachrichten = daten.get("messages") or []
            werkzeuge = daten.get("tools") or []
            art = "HAUPT" if werkzeuge else "neben"
            zeilen = []
            ausgabe = zeilen.append

            gesamt = sum(zeichen(inhalt_von(m)) for m in nachrichten)
            stufe = daten.get("reasoning_effort") or (
                daten.get("chat_template_kwargs") or {}).get("enable_thinking")
            kopf = (f"Anfrage #{nr}  {time.strftime('%H:%M:%S')}  {art}  "
                    f"Modell={daten.get('model', '?')}  Stufe={stufe}  "
                    f"stream={daten.get('stream', False)}")
            ausgabe(farbe("=" * 100, "titel"))
            ausgabe(farbe(kopf, "titel"))
            ausgabe(f"Nachrichten: {len(nachrichten)}  Zeichen: {gesamt}  "
                    f"Werkzeuge: {len(werkzeuge)}  "
                    f"System-Prompt: {zeichen(nachrichten[0].get('content') or '') if nachrichten else 0} Zeichen")
            ausgabe(self.vergleich(nachrichten))
            ausgabe(self.kuerzungen(nachrichten, werkzeuge))

            if self.volltext:
                if werkzeuge:
                    ausgabe("")
                    ausgabe(farbe(f"── WERKZEUGEBESCHREIBUNGEN ({len(werkzeuge)}) "
                                 f"{sum(zeichen(json.dumps(w, ensure_ascii=False)) for w in werkzeuge)} Zeichen",
                                 "titel"))
                    for werkzeug in werkzeuge:
                        funktion = werkzeug.get("function", werkzeug)
                        beschreibung = funktion.get("description", "")
                        parameter = json.dumps(funktion.get("parameters", {}), ensure_ascii=False, indent=1)
                        ausgabe(f"  {farbe(funktion.get('name', '?'), 'zahl')} "
                                f"({zeichen(beschreibung)} Zeichen Beschreibung, "
                                f"{zeichen(parameter)} Zeichen Parameter-Schema)")
                        ausgabe(f"  {beschreibung}")
                        ausgabe(f"  Parameter: {parameter}")
                ausgabe("")
                ausgabe(farbe("── VERLAUF (jede Nachricht vollständig)", "titel"))
                for index, nachricht in enumerate(nachrichten):
                    rolle = nachricht.get("role", "?")
                    text = inhalt_von(nachricht)
                    denk = denktext_kurzel(nachricht)
                    kennung = f"# {index:>3}  {rolle:>9}  {zeichen(text):>7} Zeichen"
                    if denk:
                        kennung += f"  (+{denk} Zeichen Denktext)"
                    ausgabe("")
                    ausgabe(farbe(f"── {kennung}", rolle if rolle in FARBEN else "zahl"))
                    ausgabe(text if text else "(leer)")
            else:
                for index, nachricht in enumerate(nachrichten):
                    rolle = nachricht.get("role", "?")
                    ausgabe(f"  #{index:>3} {rolle:>9} {zeichen(inhalt_von(nachricht)):>7} "
                            f"{inhalt_von(nachricht)[:70].replace(chr(10), ' ')}")

            self.drucke("\n".join(zeilen))
            self.schreibe(nr, "anfrage", daten, "\n".join(zeilen))
            self.startzeit[nr] = time.time()
            if self.anhalten:
                self.pforte(nr)
            return nr

    def pforte(self, nr):
        """Die Anhalte-Stelle: hier wird gelesen, notiert und erst dann weitergeleitet."""
        while True:
            hinweis = (f"Anfrage #{nr} steht. Return = ans Modell schicken · b = Befund in die "
                       f"Liste · l = Liste zeigen · a = nicht mehr anhalten")
            try:
                eingabe = input(farbe(f"\n▶ {hinweis}\n", "warn")).strip().lower()
            except (EOFError, KeyboardInterrupt):
                print("· ohne Befund weitergeleitet", flush=True)
                return
            if eingabe == "":
                return
            if eingabe == "a":
                self.anhalten = False
                print("· Anhalte-Modus aus — die restlichen Runden laufen durch", flush=True)
                return
            if eingabe == "l":
                self.zeige_befunde()
            elif eingabe == "b":
                self.befund(nr)

    def befund(self, nr):
        """Einen Befund in die Liste schreiben: wo im Prompt es steht, was dort steht und was
        daran geändert werden soll. Die Liste ist die Arbeitsgrundlage für die spätere
        Prompt-Änderung — sie wird mit dem Repo gepflegt, nicht weggeworfen."""
        orts = self.frage("Wo im Prompt? (z. B. System-Prompt Absatz 4, Werkzeug run_shell, "
                          "Nachricht #12 tool)")
        was = self.frage("Was steht dort / welches Verhalten folgt daraus?")
        aenderung = self.frage("Was soll daran geändert werden?")
        if not (orts or was or aenderung):
            print("· leer gelassen — nichts notiert", flush=True)
            return
        with open(self.befund_datei, "a", encoding="utf-8") as datei:
            datei.write(f"\n- [ ] Anfrage #{nr} ({time.strftime('%H:%M:%S')}): **{orts}** — {was}\n"
                        f"      ändern: {aenderung}\n"
                        f"      Beleg: {os.path.basename(self.ordner)}/{nr:04d}-anfrage.txt\n")
        print(farbe(f"· notiert in {self.befund_datei}", "zahl"), flush=True)

    def frage(self, text):
        try:
            return input(farbe(f"   {text}: ", "zahl")).strip()
        except (EOFError, KeyboardInterrupt):
            return ""

    def zeige_befunde(self):
        if not os.path.exists(self.befund_datei):
            print("· Liste ist noch leer", flush=True)
            return
        with open(self.befund_datei, encoding="utf-8") as datei:
            print(datei.read(), flush=True)

    def vergleich(self, nachrichten):
        """Was sich seit der vorigen Anfrage verändert hat — das ist die Stelle, an der der
        Präfix-Cache der Engine reißt, wenn er reißt."""
        # Verglichen wird der Inhalt pro Position (nicht nur die Rolle): nur so zeigt sich,
        # ob eine Nachricht, die in der vorigen Runde schon genauso dastand, diesmal anders
        # gekürzt wurde — genau das reißt den Präfix-Cache der Engine.
        signing = [hash((m.get("role", "?"), inhalt_von(m), denktext_kurzel(m))) for m in nachrichten]
        vorige = self.vorige
        if vorige is None:
            self.vorige = signing
            return "Vergleich: erste Anfrage dieses Laufs"
        gemeinsam = 0
        for index in range(min(len(signing), len(vorige))):
            if signing[index] != vorige[index]:
                break
            gemeinsam += 1
        self.vorige = signing
        return (f"Vergleich: byte-gleicher Vordergrund bis Nachricht {gemeinsam - 1}, "
                f"ab {gemeinsam} neu oder verändert ({len(signing) - gemeinsam} von "
                f"{len(signing)} Nachrichten; voriges Ende war {len(vorige)})")

    def kuerzungen(self, nachrichten, werkzeuge):
        treffer = {}
        for marke, name in KUERZUNGS_MARKE.items():
            anzahl = sum(1 for m in nachrichten if marke in inhalt_von(m))
            if anzahl:
                treffer[name] = anzahl
        if not treffer:
            return "Kürzungen: keine im Verlauf"
        return "Kürzungen: " + ", ".join(f"{name} {anzahl}×" for name, anzahl in treffer.items())

    # ── Antworten ──────────────────────────────────────────────────────────────

    def antwort(self, nr, zusammengesetzt, roh):
        with self.sperre:
            zeit = time.time() - self.startzeit.get(nr, time.time())
            inhalt = zusammengesetzt.get("inhalt", "")
            denk = zusammengesetzt.get("denktext", "")
            aufrufe = zusammengesetzt.get("tool_calls", [])
            usage = zusammengesetzt.get("usage") or {}
            zeilen = []
            ausgabe = zeilen.append
            ausgabe("")
            ausgabe(farbe(f"Antwort auf Anfrage #{nr}  nach {zeit * 1000:.0f} ms  "
                          f"finish={zusammengesetzt.get('finish_reason', '?')}  "
                          f"Prompt={usage.get('prompt_tokens', '?')} "
                          f"gecacht={usage.get('cached_tokens', '?')} "
                          f"Antwort={usage.get('completion_tokens', '?')} Tokens", "titel"))
            if denk:
                ausgabe(farbe(f"Denktext ({len(denk)} Zeichen — nicht in der Mitschrift):", "zahl"))
                ausgabe(denk)
            if inhalt:
                ausgabe(farbe(f"Antworttext ({zeichen(inhalt)} Zeichen):", "assistant"))
                ausgabe(inhalt)
            if not inhalt and not aufrufe:
                ausgabe(farbe("LEERE ANTWORT — kein Text, kein Werkzeugaufruf", "warn"))
            for aufruf in aufrufe:
                funktion = aufruf.get("function", {})
                ausgabe(farbe(f"Werkzeug-Aufruf: {funktion.get('name', '?')}", "assistant"))
                ausgabe(f"  {funktion.get('arguments', '')}")
            self.drucke("\n".join(zeilen))
            self.schreibe(nr, "antwort", zusammengesetzt, "\n".join(zeilen))
            self.lauf_zeile(nr, usage, zeit, zusammengesetzt)

    # ── Ausgaben ───────────────────────────────────────────────────────────────

    def drucke(self, text):
        if self.optionen.seitenprogramm and sys.stdout.isatty():
            try:
                process = subprocess.Popen(["less", "-R", "-F"], stdin=subprocess.PIPE,
                                           text=True, encoding="utf-8")
                process.communicate(text + "\n")
                return
            except FileNotFoundError:
                pass
        print(text, flush=True)

    def warte(self, hinweis):
        if not sys.stdin.isatty():
            print(farbe("· kein Terminal — Anhalte-Modus ohne Tastatur nicht möglich, "
                        "läuft durch", "warn"), flush=True)
            self.anhalten = False
            return
        try:
            antwort = input(farbe(f"\n▶ {hinweis}\n", "warn")).strip().lower()
        except (EOFError, KeyboardInterrupt):
            antwort = "q"
        if antwort == "a":
            self.anhalten = False
            print("· Anhalte-Modus aus — die restlichen Runden laufen durch", flush=True)
        elif antwort == "q":
            print("· Antwort wird trotzdem durchgelassen, aber danach nicht mehr angehalten",
                  flush=True)
            self.anhalten = False

    def datei(self, nr, art, text):
        pfad = os.path.join(self.ordner, f"{nr:04d}-{art}.txt")
        with open(pfad, "w", encoding="utf-8") as datei:
            datei.write(text + "\n")

    def schreibe(self, nr, art, daten, lesbar):
        """Denktext wird entfernt, bevor irgendetwas auf die Platte kommt."""
        selbst_dat = json.loads(json.dumps(daten, ensure_ascii=False, default=str))
        for nachricht in selbst_dat.get("messages", []) if isinstance(selbst_dat, dict) else []:
            if "reasoning_content" in nachricht:
                nachricht["reasoning_content"] = f"[Denktext {len(nachricht['reasoning_content'])} Zeichen]"
        selbst_dat.pop("denktext", None)
        pfad = os.path.join(self.ordner, f"{nr:04d}-{art}.json")
        with open(pfad, "w", encoding="utf-8") as datei:
            json.dump(selbst_dat, datei, ensure_ascii=False, indent=1)
        self.datei(nr, art, lesbar.replace("Zeichen Denktext", "Zeichen Denktext (nicht gespeichert)"))

    def lauf_zeile(self, nr, usage, zeit, zusammengesetzt):
        zeile = {
            "nr": nr,
            "zeit": time.strftime("%H:%M:%S"),
            "prompt_tokens": usage.get("prompt_tokens"),
            "cached_tokens": usage.get("cached_tokens"),
            "completion_tokens": usage.get("completion_tokens"),
            "elapsed_ms": int(zeit * 1000),
            "finish_reason": zusammengesetzt.get("finish_reason"),
            "werkzeug_aufrufe": [a.get("function", {}).get("name")
                                 for a in zusammengesetzt.get("tool_calls", [])],
        }
        with open(os.path.join(self.ordner, "lauf.jsonl"), "a", encoding="utf-8") as datei:
            datei.write(json.dumps(zeile, ensure_ascii=False) + "\n")


# ── Antwort aus dem Stream zusammensetzen ──────────────────────────────────────

def sse_sammeln(roh):
    """Aus den SSE-Zeilen eines Chat-Completions die Antwort zusammensetzen."""
    ergebnis = {"inhalt": "", "denktext": "", "tool_calls": [], "usage": {}, "finish_reason": None}
    teile = {}
    for zeile in roh.decode("utf-8", "replace").splitlines():
        if not zeile.startswith("data:"):
            continue
        daten = zeile[5:].strip()
        if daten == "[DONE]":
            continue
        try:
            paket = json.loads(daten)
        except json.JSONDecodeError:
            continue
        if paket.get("usage"):
            ergebnis["usage"] = paket["usage"]
        for wahl in paket.get("choices") or []:
            rand = wahl.get("delta") or wahl.get("message") or {}
            ergebnis["inhalt"] += rand.get("content") or ""
            ergebnis["denktext"] += rand.get("reasoning_content") or ""
            if wahl.get("finish_reason"):
                ergebnis["finish_reason"] = wahl["finish_reason"]
            for aufruf in rand.get("tool_calls") or []:
                index = aufruf.get("index", 0)
                slot = teile.setdefault(index, {"function": {"name": "", "arguments": ""}})
                funktion = aufruf.get("function") or {}
                if funktion.get("name"):
                    slot["function"]["name"] += funktion["name"]
                if funktion.get("arguments"):
                    slot["function"]["arguments"] += funktion["arguments"]
    ergebnis["tool_calls"] = [teile[k] for k in sorted(teile)]
    return ergebnis


def json_antwort(roh):
    try:
        paket = json.loads(roh.decode("utf-8", "replace"))
    except json.JSONDecodeError:
        return {"inhalt": roh.decode("utf-8", "replace")[:2000], "denktext": "",
                "tool_calls": [], "usage": {}, "finish_reason": "kein JSON"}
    wahl = (paket.get("choices") or [{}])[0]
    nachricht = wahl.get("message") or {}
    return {
        "inhalt": nachricht.get("content") or "",
        "denktext": nachricht.get("reasoning_content") or "",
        "tool_calls": nachricht.get("tool_calls") or [],
        "usage": paket.get("usage") or {},
        "finish_reason": wahl.get("finish_reason"),
    }


# ── der eigentliche Durchleiter ────────────────────────────────────────────────

class Handler(http.server.BaseHTTPRequestHandler):
    protokoll_version = "HTTP/1.1"

    def log_message(self, *args):
        pass  # das eigene Protokoll ist ausführlich genug

    def do_GET(self):
        self.durchleiten(b"")

    def do_POST(self):
        laenge = int(self.headers.get("Content-Length") or 0)
        self.durchleiten(self.rfile.read(laenge) if laenge else b"")

    def durchleiten(self, koerper):
        pfad = urllib.parse.urlparse(self.path).path
        optionen = self.server.optionen
        mitgeschnitten = None
        nr = None
        if pfad.endswith("/chat/completions") and koerper:
            try:
                mitgeschnitten = json.loads(koerper.decode("utf-8"))
            except json.JSONDecodeError:
                print(farbe(f"· {pfad}: Anfrage ist kein JSON — wird nur durchgereicht", "warn"),
                      flush=True)
            if mitgeschnitten is not None:
                nr = self.server.mitschnitt.anfrage(mitgeschnitten)
        else:
            print(farbe(f"· {self.command} {pfad} ({len(koerper)} Byte) — kein Chat, durchgereicht",
                        "zahl"), flush=True)

        ziel = urllib.parse.urlparse(optionen.ziel)
        verbindungsklasse = http.client.HTTPSConnection if ziel.scheme == "https" else http.client.HTTPConnection
        verbindung = verbindungsklasse(ziel.hostname, ziel.port or (443 if ziel.scheme == "https" else 80),
                                       timeout=optionen.zeitlimit)
        header = {schluessel: wert for schluessel, wert in self.headers.items()
                  if schluessel.lower() not in ("host", "content-length", "connection", "accept-encoding")}
        try:
            verbindung.request(self.command, self.path, body=koerper or None, headers=header)
            antwort = verbindung.getresponse()
        except (OSError, http.client.HTTPException) as fehler:
            text = f"Engine nicht erreichbar über {optionen.ziel}: {fehler}".encode()
            self.send_response(502)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(text)))
            self.end_headers()
            self.wfile.write(text)
            print(farbe("✗ " + text.decode(), "warn"), flush=True)
            verbindung.close()
            return

        self.send_response(antwort.status)
        for schluessel, wert in antwort.getheaders():
            if schluessel.lower() in ("transfer-encoding", "content-length", "connection"):
                continue
            self.send_header(schluessel, wert)
        self.send_header("Connection", "close")
        self.end_headers()

        stuecke = []
        abgebrochen = False
        try:
            while True:
                stueck = antwort.read(8192)
                if not stueck:
                    break
                stuecke.append(stueck)
                self.wfile.write(stueck)
                self.wfile.flush()
        except (OSError, http.client.HTTPException) as fehler:
            abgebrochen = True
            print(farbe(f"· Stream abgebrochen: {fehler}", "warn"), flush=True)
        verbindung.close()

        if nr is not None:
            roh = b"".join(stuecke)
            zusammengesetzt = (sse_sammeln(roh) if "text/event-stream" in
                               (antwort.getheader("Content-Type") or "") else json_antwort(roh))
            if abgebrochen:
                zusammengesetzt["finish_reason"] = (zusammengesetzt.get("finish_reason") or "?") + " (unvollständig)"
            self.server.mitschnitt.antwort(nr, zusammengesetzt, roh)
        self.close_connection = True


# ── Selbsttest ohne Netzwerk ───────────────────────────────────────────────────

def beispiel(optionen):
    """Eine gespeicherte Anfrage aus einem Protokoll durch dieselbe Anzeige jagen."""
    with open(optionen.beispiel, encoding="utf-8") as datei:
        for index, zeile in enumerate(datei):
            if index + 1 != optionen.nr:
                continue
            daten = json.loads(zeile).get("request") or json.loads(zeile)
            m = Mitschnitt(optionen)
            m.anhalten = False
            m.anfrage(daten)
            antwort = json.loads(zeile).get("response")
            if antwort:
                zusammengesetzt = {
                    "inhalt": antwort.get("content") or "",
                    "denktext": "",
                    "tool_calls": antwort.get("tool_calls") or [],
                    "usage": {"prompt_tokens": antwort.get("prompt_tokens"),
                              "cached_tokens": antwort.get("cached_tokens"),
                              "completion_tokens": antwort.get("completion_tokens")},
                    "finish_reason": antwort.get("finish_reason"),
                }
                if antwort.get("reasoning_chars"):
                    zusammengesetzt["denktext"] = f"[{antwort['reasoning_chars']} Zeichen Denktext — im Protokoll nicht gespeichert]"
                m.antwort(1, zusammengesetzt, b"")
            return 0
    print(farbe(f"· Zeile {optionen.nr} in {optionen.beispiel} nicht gefunden", "warn"))
    return 1


def main():
    parser = argparse.ArgumentParser(description="Horst-Modell-Anfragen mitschneiden")
    parser.add_argument("--port", type=int, default=8099)
    parser.add_argument("--ziel", default="http://127.0.0.1:8080",
                        help="die echte Engine, an die weitergeleitet wird")
    schritt = parser.add_mutually_exclusive_group()
    schritt.add_argument("--schritt", dest="schritt_modus", action="store_true", default=True,
                         help="jede Anfrage anhalten (Standard)")
    schritt.add_argument("--durch", dest="schritt_modus", action="store_false",
                         help="nichts anhalten, alles durchlaufen")
    detail = parser.add_mutually_exclusive_group()
    detail.add_argument("--voll", dest="kurz", action="store_false",
                        help="Volltext (Standard)")
    detail.add_argument("--kurz", dest="kurz", action="store_true",
                        help="nur Zahlen und Köpfe")
    parser.add_argument("--mitschrift", default=os.path.join("sessions", "horst_mitschnitt"))
    parser.add_argument("--befunde", default=None,
                        help="Liste der Befunde (Standard: BEFUNDE.md in der Mitschrift)")
    parser.add_argument("--zeitlimit", type=float, default=1800.0)
    parser.add_argument("--seitenprogramm", action="store_true",
                        help="die Ausgabe durch less laufen lassen")
    parser.set_defaults(kurz=False)
    parser.add_argument("--beispiel", help=" gespeicherte Anfrage anzeigen und beenden")
    parser.add_argument("--nr", type=int, default=1, help="Zeile in --beispiel")
    optionen = parser.parse_args()

    if optionen.beispiel:
        return beispiel(optionen)

    server = http.server.ThreadingHTTPServer(("127.0.0.1", optionen.port), Handler)
    server.optionen = optionen
    server.mitschnitt = Mitschnitt(optionen)
    print(farbe(f"Horst-Mitschnitt auf http://127.0.0.1:{optionen.port} → {optionen.ziel}", "titel"), flush=True)
    print(f"Modus: {'Anhalten vor jeder Anfrage' if optionen.schritt_modus else 'durchlaufend'}, "
          f"{'Volltext' if not optionen.kurz else 'Kurzfassung'}", flush=True)
    print(f"Mitschrift: {os.path.abspath(server.mitschnitt.ordner)}", flush=True)
    print(farbe("Horst so starten:  HORST_API_BASE=http://127.0.0.1:%d horsti" % optionen.port, "zahl"), flush=True)
    print("Strg-C beendet den Mitschnitt. Die Engine läuft dabei unverändert weiter.\n", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\n· Mitschnitt beendet")
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
