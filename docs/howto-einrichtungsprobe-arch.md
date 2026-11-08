# Prüfliste: Einrichtungsroutine auf einer echten Arch-Kiste

Die Übungsläufe dieser Entwicklung haben mit Stümmeln gearbeitet (fake `pacman`,
`curl`, `cmake`, `git`). Sie haben bewiesen, dass die Verdrahtung stimmt — dass die
Routine ihre Merker schreibt, dass Horst beim ersten Start die gemerkte Adresse
benutzt, dass der Umschalter ausführbar wird und richtige Pfade bekommt.

**Nicht bewiesen ist, was diese Liste prüft:** dass der Ablauf auf einer echten,
nagelneuen Arch-Installation durchläuft. Dafür gibt es hier keinen Ersatz.

Aufgerufen wird: `./build-installer-arch.sh` → Installer starten → Knopf
„Horst soll sich selbst einrichten" (oder im Terminal: `horst --einrichtung`).

---

## Stufe 0 — Vorbereitung der Kiste

- [ ] Frisches Arch (`base` + `base-devel`), nichts installiert außer dem, was die
      Installation selbst mitbringt. Kein llama.cpp, kein Strata, kein Modellordner.
- [ ] Horst-Zweig `feature/thinking-reasoning` ausgecheckt, Stand `8150c76` oder neuer.
- [ ] `./build-installer-arch.sh` läuft durch. Erwartet: das Installer-Programm liegt im
      `installer/`-Buildordner. Erwartet **nicht**: dass etwas installiert wird.
- [ ] Ein Terminalprogramm ist **vorhanden** (`ptyxis`, `kitty`, `gnome-terminal`, `xterm`
      …). Für Stufe 5 wird zusätzlich der Fall ohne Terminalprogramm gebraucht.

## Stufe 1 — Das Fenster, bevor etwas passiert

- [ ] Erste Seite zeigt die Nachschau: Grafikkarte und „schon antwortende Server".
- [ ] Auf einer nackten Kiste steht da: kein Server. Das ist richtig so.
- [ ] Klickbox-Seite: Engine (llama.cpp / Strata), Modellordner (Standard oder eigener),
      Bild-Erzeugung (ja/nein), FLUX-Fassung (klein 16,9 GB / voll 24,6 GB).
- [ ] **Noch nichts installiert.** Kontrollieren:
      `pacman -Qq llama-cpp` → meldet nichts. Es wird erst nach der Übergabe installiert.

## Stufe 2 — Der sichtbare Lauf im Terminal

- [ ] Nach der Übergabe öffnet sich ein Terminalfenster mit der Routine.
- [ ] Die Zusammenfassung am Schluss wird gelesen — sie sagt, **was nicht** eingerichtet
      wurde. Das ist der wichtigste Teil des ganzen Laufs.
- [ ] Der Fortschrittsbalken im Fenster bewegt sich (`Fortschritt: <zweig> <x>/<y>`).
- [ ] Am Ende steht in `~/.local/share/horsti/einrichtung-fortschritt.txt` die Zeile
      `Fortschritt: fertig`. Fehlt sie, ist die Routine abgestürzt — nicht abgebrochen.

## Stufe 3 — Was danach wirklich da sein muss

| Engine | Prüfen | Soll |
|---|---|---|
| llama.cpp | `pacman -Qq llama-cpp` | Paket ist da |
| llama.cpp | `which llama-server` | ausführbare Datei im Standardordner |
| llama.cpp | `cat ~/.config/llama/server/environment.conf` | Zeile `LLAMA_ARG_PORT=8080` |
| Strata | `~/.local/bin/strata` | vorhanden; `strata --status` nennt eine Adresse |
| beide | `cat ~/.local/share/horsti/.server_hint` | **eine** Adresse, eine Zeile |
| beide | `~/.config/horst/config.json` | **darf nicht existieren** (sonst kein Willkommensdialog) |

FLUX an, zusätzlich:

| Prüfen | Soll |
|---|---|
| `~/.local/share/horsti/stable-diffusion.cpp/build/bin/sd-cli` | vorhanden und ausführbar |
| `<Modellordner>/flux-2-klein-9b/{diffusion,text_encoders,vae}` | Dateien mit echtem Inhalt (GB, nicht Nullzeilen) |
| `~/.local/share/horsti/flux-umschalter.sh` | Modus `0755`, `MASCHINE_*`-Zeile gefüllt |
| `~/.local/share/horsti/flux_eingerichtet.json` | vorhanden |
| `~/.local/share/horsti/flux-umschalter-vorlage.sh` | vorhanden, Maschinenblock **leer** |

FLUX aus: es gibt keine `flux-umschalter.sh`, keinen Bauordner, keine
`flux_eingerichtet.json`.

## Stufe 4 — Erster Start von Horst

- [ ] `horst` starten. Erwartet: der **Willkommens-Dialog erscheint** (das ist der Beweis,
      dass `config.json` nicht zerstört wurde).
- [ ] Horst loggt die Adresse, die es abfragt — die muss mit der aus `.server_hint`
      übereinstimmen, **nicht** mit der Standardadresse, wenn die Routine eine andere
      gemerkt hat.
- [ ] Horst noch einmal starten: der Willkommens-Dialog kommt **nicht** noch einmal.

**Was hier auffallen wird, und richtig ist:** Bei llama.cpp ist das Paket installiert und
der Port gesetzt, aber **der Server läuft nicht** und **es liegt kein Text-Modell**. Der
Willkommens-Dialog meldet dann „kein Server gefunden". Das ist keine Störung — die Routine
startet die Engine bewusst nicht (Entwurf E15) und lädt für llama.cpp kein Text-Modell
(siehe „Was noch nicht gebaut ist" unten). Der erste echte Text-Lauf braucht also noch
einen Start des Dienstes und ein Modell.

## Stufe 5 — Die fünf Fälle, die einen Anfänger treffen

Jeden absichtlich herbeiführen, nicht überlesen.

1. **Karte ohne `compute_cap` oder ganz ohne Karte.** Erwartet: das Fenster stürzt nicht ab
   und rät keinen Backend-Namen — es fragt nach, welches Backend-Paket genommen wird.
2. **Kein Terminalprogramm installiert.** Erwartet: die Routine verschwindet nicht still;
   es steht eine Meldung im Fenster, dass kein Terminal gefunden wurde.
3. **8080 ist belegt von etwas, das kein Server ist** (z. B. ein fremder Dienst).
   Erwartet: **kein** Ausweichen auf einen anderen Port — die Routine fragt nach.
4. **`config.json` durch den Lauf.** Erwartet: sie entsteht nicht. Wenn sie doch entsteht,
   ist der Willkommens-Dialog beim nächsten Start weg — das ist der schwerste Fehler, den
   diese Routine machen kann.
5. **Abbruch mitten im FLUX-Download** (Netzwerk kappen) oder **Bau-Fehler**
   (`cmake` absichtlich scheitern lassen). Erwartet: die Zusammenfassung sagt, dass die
   Bild-Erzeugung nicht eingerichtet ist; der Rest (Engine, Modellordner) bleibt trotzdem
   benutzbar; beim nächsten Lauf wird an der gleichen Stelle weitergemacht (Download setzt
   fort, Bauordner wird aktualisiert statt neu geholt).

## Stufe 6 — Bild-Erzeugung, falls FLUX an

- [ ] `~/.local/share/horsti/flux-umschalter.sh "ein Auto auf einer Wiese"` läuft durch.
- [ ] Das Bild landet in `~/Bilder/KI/flux/` — **niemals** im Modellordner.
- [ ] Danach läuft der Text-Server wieder (der Umschalter hält ihn an und startet ihn neu).
- [ ] Horst kann dasselbe über das FLUX-Skill (`src/skills/flux-umschalter.md`).

---

## Was noch nicht gebaut ist (nicht suchen — es gibt es nicht)

1. **Kein Download eines Text-Modells für llama.cpp.** Die Routine fragt einen Modellrang
   ab und merkt sich die Wahl, lädt aber nichts.
2. **Kein Start der Engine.** llama.cpp wird installiert und der Port gesetzt, der Dienst
   wird nicht gestartet (E15: ein neu eingerichteter Server wird nicht gestartet).
3. **Kein Testbild nach der Bild-Erzeugung** (Entwurf 3.6 sieht es vor).
4. **Keine Prüfung der FLUX-Merkerdatei durch Horst selbst** — `flux_eingerichtet.json`
   wird geschrieben, aber nichts liest sie beim Start.

Diese vier Punkte sind keine Fehler beim Abarbeiten dieser Liste. Wenn sie fehlen, fehlt
umgesetzte Plan-Arbeit, keine Prüfung.
