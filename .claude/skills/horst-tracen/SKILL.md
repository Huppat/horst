---
name: horst-tracen
description: Mitschnitt zwischen Horst und der Engine — zeigt jede Modell-Anfrage vollständig (System-Prompt, alle Werkzeugbeschreibungen, jeden Verlaufs-Turn) und hält sie an, bevor sie das Modell erreicht. Nutze dieses Skill, wenn der Nutzer wissen will, WAS GENAU ans Modell geht ("was landet im Kontext", "zeig mir die Anfrage, bevor sie weggeht", "irgendwas Müll in seinen Anweisungen", "warum macht der das", "der liest nur, er arbeitet nicht", "horst tracen", "Mitschnitt", "Trace"), wenn ein Verhalten von Horst (Lese-Schleifen, ignorierte Einsprüche, Schritte, die nie abgehakt werden) auf Anweisungen im Kontext zurückgeführt werden soll, oder wenn eine Änderung an Prompt, Werkzeugbeschreibungen oder Kontext-Kürzung an ihrem echten Ergebnis geprüft werden soll. Für das reine Mitlesen eines LAUFENDEN Tasks (Tool-Calls, Antworten, IPC) ist `connect-to-horst` richtig — dieses Skill geht eine Stufe tiefer, an die Modell-Anfrage selbst.
---

# Horst tracen — sehen, was ans Modell geht

Horst (Rust-Backend + Electron-UI in diesem Repo) schickt jede Modell-Anfrage an die Adresse
in `HORST_API_BASE` (`src/main.rs:113`; die Umgebungsvariable gewinnt vor der gespeicherten
Adresse, und `electron/main.js:99` gibt die Umgebung an das Backend weiter). Der Mitschnitt
`mitschnitt.py` in diesem Ordner hängt sich dazwischen: er zeigt die Anfrage **vollständig**,
hält sie an, und leitet sie erst nach Return an die Engine weiter. Engine, Konfiguration und
Oberfläche werden dabei nicht angefasst.

**Warum einklinken und nicht Protokoll lesen:** `sessions/horst_llm_delta.jsonl` beschreibt
die Vergangenheit — erst nach der Runde, und nie in dem Augenblick, in dem die Entscheidung
fällt. Wer herausfinden will, welche Anweisung im Kontext ein Verhalten auslöst, muss die
Anfrage sehen, **bevor** sie weggeht, und sehen, was sich seit der vorigen Runde darin
verschoben hat.

## Ablauf eines Tracelaufs

1. **Engine laufen lassen, wie sie ist.** Niemals neu starten, nicht anrühren, keine Proben
   gegen sie fahren — sie hat `--parallel 1`, und der Nutzer arbeitet sonst damit.

2. **Spur der Konfiguration legen** — wichtig, und der Punkt, an dem man leicht falsch
   abbiegt: `HORST_API_BASE` steuert **nur** die Start-Prüfung (`/health`, `/props`) und die
   Embeddings. Jede echte Modell-Anfrage einer Aufgabe holt sich die Adresse aus
   `local_api_base` in `~/.local/share/horsti/config.json` (`build_runtime_config`,
   `src/ipc.rs:1027`). Deshalb muss **die Konfiguration** auf den Mitschnitt zeigen, nicht nur
   die Umgebung. Kopie anlegen, ohne die 633 MB Bildmodelle:

   ```bash
   SPUR=/tmp/horst-spur; rm -rf "$SPUR"; mkdir -p "$SPUR/horsti"
   tar -C ~/.local/share/horsti --exclude=stable-diffusion.cpp -cf - . | tar -C "$SPUR/horsti" -xf -
   python3 -c "
   import json; p='$SPUR/horsti/config.json'; d=json.load(open(p))
   d['local_api_base']='http://127.0.0.1:8099'; json.dump(d, open(p,'w'), indent=2)"
   ```

   Die echte Konfiguration des Nutzers bleibt unberührt; `XDG_DATA_HOME` entscheidet, welche
   Konfiguration Horst liest (`src/config.rs:4`).

3. **Mitschnitt starten**, und zwar **aus dem Ordner, in dem später Horst läuft** (dorthin
   schreibt er die Mitschrift und die Befund-Liste):

   ```bash
   mkdir -p ~/horst-tracelauf && cd ~/horst-tracelauf
   python3 <repo>/.claude/skills/horst-tracen/mitschnitt.py --seitenprogramm
   ```

   Er hört auf `127.0.0.1:8099` und leitet an `http://127.0.0.1:8080` weiter (`--port`,
   `--ziel`) — die Engine selbst ändert sich nicht, sie bleibt auf 8080. Standard:
   **Anhalten vor jeder Anfrage** und **Volltext**. `--durch` = nichts anhalten,
   `--kurz` = nur Zahlen und Köpfe, `--mitschrift ORDNER` = wohin die Dateien geschrieben
   werden (Standard `sessions/horst_mitschnitt/`), `--befunde DATEI` = die Befund-Liste.

4. **Horst in einem frischen Ordner starten**, mit der Spur-Konfiguration:

   ```bash
   cd ~/horst-tracelauf
   XDG_DATA_HOME=/tmp/horst-spur horsti
   ```

   Der Startordner ist Horsts Workspace (Verlauf, Fakten, Protokolle landen dort). Frischer
   Ordner = frischer Verlauf. Im Fenster die Aufgabe geben, um die es wirklich geht — der
   Mitschnitt läuft mit, während sie abgearbeitet wird.

5. **Lesen, was durchläuft.** Pro Anfrage stehen da: Kopf (Nummer, Zeit, HAUPT oder neben,
   Modell, Denk-Stufe, stream), Zahlen (Nachrichten, Zeichen, Werkzeuge, System-Prompt-Länge),
   **Vergleich** mit der vorigen Anfrage, **Kürzungen**, dann alle Werkzeugbeschreibungen und
   dann jede Nachricht vollständig. Nach dem Return kommt die Antwort: Denktext (nur auf dem
   Bildschirm), Antworttext, Werkzeug-Aufrufe mit Argumenten, und `Prompt / gecacht / Antwort`
   in Tokens.

6. **Beenden:** Strg-C auf dem Mitschnitt, Horst-Fenster zu. Danach Horst wieder **ohne**
   `XDG_DATA_HOME` starten — sonst zeigt seine Konfiguration weiter auf einen toten Mitschnitt.
   Die Spur unter `/tmp/horst-spur` kann bleiben (sie enthält keine Bildmodelle, 548 KB).

## Befunde sammeln und daraus den Prompt ändern

Die Anhalte-Stelle ist gleichzeitig die Stelle, an der Notizen entstehen. Dort gelten vier
Tasten:

- **Return** — Anfrage ans Modell schicken.
- **b** — Befund aufnehmen. Der Mitschnitt fragt drei Dinge: *wo im Prompt* (z. B.
  „System-Prompt Absatz 4", „Werkzeug run_shell", „Nachricht #12 tool"), *was dort steht* und
  *was daran geändert werden soll*. Der Eintrag kommt in `BEFUNDE.md` in der Mitschrift, mit
  Verweis auf die Mitschrift-Datei dieser Anfrage.
- **l** — die Liste zeigen.
- **a** — Anhalte-Modus aus, die restlichen Runden laufen durch.

`BEFUNDE.md` ist die Arbeitsgrundlage danach: Jede Zeile ist eine mögliche Änderung an
System-Prompt (`system_prompt` in `src/agent/tools.rs`), an einer Werkzeugbeschreibung
(eben dort), an einer nachträglichen Anweisung (`instruction_parts` in
`src/agent/runner/mod.rs`) oder an den Kürzungsregeln (`src/agent/context_janitor.rs`). Beim
Abarbeiten der Liste zuerst die Beleg-Datei lesen — die Befund-Zeile ist ein Merker, der
Wortlaut steht in der Mitschrift.

## Worauf man achtet

- **Der Vergleich.** Steht dort „byte-gleicher Vordergrund bis Nachricht 240", ist der
  Präfix-Cache der Engine nutzbar. Kommt eine viel frühere Position, hat eine Regel von
  `src/agent/context_janitor.rs` etwas umgeschrieben, das schon genauso draußen war — dann
  zahlt die Engine den ganzen Prompt neu (gemessen: 145 s für 244.000 Tokens).
- **Der System-Prompt und die 26 Werkzeugbeschreibungen** (zusammen rund 19.000 Zeichen pro
  Anfrage, in jeder). Das sind die Anweisungen, die das Modell in jeder Runde neu liest. Wenn
  eine Beschreibung das Modell zu etwas drängt, das es wiederholt, steht sie hier.
- **Werkzeugmischung über die Runden.** Viele `read_file` hintereinander ohne `edit_file`
  und ohne `setze_plan` ist die Lese-Schleife: der Plan rückt nicht, am Projekt ändert sich
  nichts, und das Fenster zeigt stillstehende Schritt-Zahlen.
- **Einsprüche.** Ein `EINSPRUCH DES NUTZERS`-Turn muss die letzte Nachricht seiner Runde
  sein; in derselben Runde darf kein Plan-Hinweis stehen (siehe `einspruch_frisch` in
  `src/agent/runner/mod.rs`).
- **Nebenaufrufe** (keine Werkzeuge, zwei bis wenige Nachrichten: Verdichten, Fakten,
  Zusammenfassen) laufen mit Denk-Stufe off. Taucht dort Denken auf, stimmt die Stufe nicht.

## Beispiel, das dieses Skill beantworten soll

Lauf vom 16.12.2026, 23:09–23:35, frischer Auftrag in `pagoda/test` (Version 0.1.273):
34 Haupt-Runden, dabei **28-mal `read_file`, 5-mal `edit_file`, 1-mal `search_in_files`,
`setze_plan` nie** — seit 30 Minuten keine geänderte Datei im Projekt, Plan die ganze Zeit auf
Schritt 1 von 7. Der Nutzer sah nur Lesen. Die Frage an den Trace: Welcher Text im Kontext
sagt dem Modell, dass es erst alles lesen soll, bevor es etwas baut?

## Selbsttest ohne Engine

```bash
python3 <repo>/.claude/skills/horst-tracen/mitschnitt.py \
    --beispiel <projekt>/sessions/horst_llm_delta.jsonl --nr 57 --mitschrift /tmp/ms
```

Eine gespeicherte Anfrage durch dieselbe Anzeige jagen — kein Netzwerk, die Engine wird nicht
berührt. Erwartet: vollständiger System-Prompt, alle Werkzeugbeschreibungen, jede Nachricht,
und in den Dateien unter `/tmp/ms` der Denktext nur als Zeichenzahl. (Im Protokoll steht kein
`model`-Feld, deshalb zeigt `--beispiel` `Modell=?`.)

## Grenzen und Regeln

- **Denktext darf nicht auf die Platte.** `reasoning_content` wird live angezeigt, aber in
  den Mitschrift-Dateien steht nur „[Denktext N Zeichen]" — dieselbe Regel, die Horst selbst
  zieht (`record_reasoning` in `src/agent/runner/mod.rs`). Beim Auswerten nicht umgehen.
- **Eine Instanz zur Zeit.** Der Mitschnitt sieht alle Instanzen, die auf 8099 zeigen; die
  Engine hat einen einzigen Bearbeitungsplatz. Nicht parallel zum Task des Nutzers tracen.
- **Anhalten heißt blockieren.** Im Anhalte-Modus steht Horst, bis Return gedrückt wird —
  eine Anfrage kann so lange offenstehen, wie man liest. `a` schaltet den Anhalte-Modus für
  die übrigen Runden ab.
- **Abbruch eines Streams** wird in der Mitschrift als „unvollständig" vermerkt, nicht
  verschluckt.
- Der Mitschrift-Ordner (`sessions/horst_mitschnitt/`) gehört zum Projektordner und wird
  nicht committet.
