# Installationsroutine für Arch — Entwurf

Stand 8.11.2026. Dieser Entwurf ersetzt für die **Ersteinrichtung** die Überlegungen aus
`2026-11-07-flux-im-installer-design.md`. Der FLUX-Teil (stable-diffusion.cpp, Modell-URLen,
Umschalter) gilt weiter und wird hier nur berührt, wo sich seine Einordnung geändert hat.

## 1. Warum

Die Einrichtung, die Horst beim ersten Start macht, ist auf Debian gebaut und endet auf Arch, bevor
die erste Frage gestellt wird. Außerdem kennt sie nur eine Engine (llama.cpp) und stellt nie die
Frage, was installiert werden soll.

**Ausgangspunkt ist eine nagelneue, leere Arch-Installation** — kein Inferenz-Server, kein Modell,
nichts eingerichtet (E11). Was auf einem schon eingerichteten Rechner läuft, gehört nicht zum
Entwurf und wird hier auch nicht nachgesehen. Nachgeschaut wird nur durch die Routine selbst, auf
dem Rechner, auf dem sie gerade läuft.

Ziel: eine Einrichtungsroutine, die auf Arch durchläuft, zuerst nachschaut, was schon da ist, und
für den Fall, dass **nichts** da ist — kein Inferenz-Server und kein Modell — alles anbietet und
das Ausgewählte einrichtet. Der Nutzer schaut in einem sichtbaren Fenster zu und bekommt vor jeder
großen Aktion die Größe und eine Zeitansage.

## 2. Was entschieden ist (Entscheidungen des Nutzers)

| # | Entscheidung |
|---|---|
| E1 | **Strata steht bei der Installation zur Auswahl.** llama.cpp bleibt. Andere Server werden nicht angeboten; die Ausweich-Option im Modellmenü (`src/horsti_llm_server_setup.sh:272`) und ihr Abbruch-Zweig (Zeile 313-317) entfallen. |
| E2 | **Ein schon vorhandener Server wird in Ruhe gelassen.** Nicht aktualisieren, nicht verschieben, nicht anfassen — nur benutzen. |
| E3 | **Der Port eines schon laufenden Servers wird herausgefunden**, nicht 8080 vorausgesetzt. |
| E4 | **FLUX braucht keinen Inferenz-Server.** `sd-cli` und die FLUX-Modelle sind ein eigener Download-Zweig, unabhängig davon, welche Engine gewählt wurde. Die Frage nach der Bild-Erzeugung kommt **nach** der Servererkennung. |
| E5 | **Form B:** Das Installer-Fenster fragt nicht nur ab, es macht auch — mit Hinweis vorher („dauert etwa …, lädt … GB"), mit Download-Balken, Restzeit und Zwischenschritten. |
| E6 | **Strata geben wir ab:** wir starten nur das richtige Strata-Installationsprogramm und danach `strata launch`, warten auf das Ende und prüfen das Ergebnis. Modellwahl, Engine-Auswahl und Modell-Aufbereitung übernimmt Strata selbst. |
| E7 | **Ankreuzen im Qt-Fenster** statt Fragen im Terminal — „angenehmer für den User und professioneller". |
| E8 | Recherche nur **ein Auftrag nach dem anderen**, und nichts erfinden: was nicht belegt ist, steht als offen da. |
| E9 | **Der Installer bekommt eine zweite Seite.** Unten auf „Installieren" drücken → es erscheint im selben Installer-Fenster eine neue Seite mit Klickboxen, in denen angekreuzt wird, was man haben will. |
| E10 | **Es wird nicht nach einem Modellordner gesucht.** Es wird **gefragt**, ob schon einer vorhanden ist. Bei „ja" öffnet sich ein **Dateiauswahlfenster** zum Auswählen — der Ordner kann heißen, wie er will. Ein Name wird vorausgesetzt, nicht erraten. |
| E11 | Was auf einem schon eingerichteten Rechner läuft, ist für den Installer **ohne Bedeutung**. Der Installer wird für eine frische Arch-Installation gebaut. |
| E17 | **Einbettungen sind tot.** Es gibt in Horst kein Embedding mehr, der Code dazu ist toter Code. Die Bild-Erzeugung über FLUX ist davon nicht gemeint und bleibt. |
| E18 | llama.cpp kommt auf Arch **als Paket `llama-cpp`** aus `extra` — nicht als Selbstbau. |
| E19 | Die neue Einrichtung kommt in eine **eigene neue Datei**. Das alte Einrichtungs-Skript wird **nicht überschrieben**; es bleibt erhalten (Backup). |
| E20 | Die llama.cpp-Einrichtung ist **vorgegeben** (bestehender Ablauf, jetzt mit dem Paket), und Strata richtet sich **selbst** ein (E6). Über die Installation der beiden Engines ist nichts mehr zu entscheiden. |
| E12 | Kein vorhandener Modellordner: gefragt wird, ob ein **eigener Ordner ausgewählt oder erstellt** wird **oder der Standardordner des zu installierenden Programms** genommen wird. Bei **Strata** muss ein Modellordner nur dann angegeben werden, wenn er **vom Standard abweicht**. |
| E14 | **LM Studio und Ollama werden aufgespürt**, wenn sie schon installiert sind — aber **nie** vom Installer installiert. Sie kommen nur als „schon da, benutzen?" vor. |
| E16 | **Ports werden nicht verstellt**, nur weil einer belegt ist. Und was gefunden wird und **nicht läuft**, wird **den Nutzer gefragt** — der Installer entscheidet das nicht allein. |
| E15 | Läuft auf demselben Port schon eine andere Engine, **wird die benutzt**. Die neu eingerichtete Engine wird dann **nur installiert, nicht gestartet**. |
| E13 | Es wird **genau eine** Engine ausgewählt — nicht mehr als eine. „Mindestens eine" gilt für **Modelle**, nicht für Engines. Ohne ausgewählte Engine geht es nicht weiter. |

## 3. Ist-Zustand (geprüft, nicht vermutet)

**Installer-Programm** (`installer/horst-installer.cpp`, 425 Zeilen Qt):
- Fragt nichts. Es gibt keinen Dialog außer dem Knopf „Installieren" (Zeile 364) und einer
  Ankreuzbox „Technische Details anzeigen" (Zeile 342). Vorhandene Bauteile: `QLabel`,
  `QProgressBar`, `QCheckBox`, `QPushButton`, `QVBoxLayout`.
- Startet `pkexec pacman -U --noconfirm` mit vier eng gefassten `--overwrite`-Mustern
  (`/opt/Horst/*`, `/usr/bin/horsti`, Desktop-Datei, Icon) — Zeile 199-209.

**Einrichtungsskript** (`src/horsti_llm_server_setup.sh`, 541 Zeilen):
- Zeile 68-70: `if ! command -v apt-get` → `fail "Dieses Skript unterstützt nur
  Debian/Ubuntu/Mint (apt nicht gefunden)."; finish 3`. **Das ist der Abbruch auf Arch**, und er
  liegt vor *allen* Fragen.
- Dahinter, unerreichbar: Grafikkarten-Auswahl (76-113), Server-Ordner (207), Modell-Ordner (211),
  Modellwahl (272-288), Vision-Frage (355-371).
- Frage nach der **Engine** existiert nicht. Das Skript heißt „Lokalen KI-Server einrichten
  (llama.cpp)" und kennt nur llama.cpp.
- Trockenlauf ist uneinheitlich: Zeile 42 und 511 prüfen auf den Wert `1`, Zeile 53, 103, 190, 277
  und 356 prüfen nur, ob die Variable gesetzt ist. `HORSTI_LLMSETUP_DRYRUN=0` heißt deshalb:
  echt ausführen, aber **keine** Fragen stellen.
- Build-Pakete (Zeile 408-412) sind apt-Namen: `build-essential cmake git libcurl4-openssl-dev`,
  bei Vulkan zusätzlich `libvulkan-dev glslang-tools`.
- llama.cpp-Modellstufen (Zeile 219-232): Qwen3-4B (2 500 MB), Qwen3-8B (5 000 MB), Qwen3-14B
  (9 500 MB), Qwen3.6-35B-A3B MoE (22 600 MB, mit `mmproj-BF16.gguf`), alle von `unsloth`.
- Serverstart fest auf `--host 0.0.0.0 --port 8080` (Zeile 496), Startskript `~/bin/ki-server.sh`,
  kein Autostart.
- Hinweis am Ende (Zeile 536-539): „Horsti nutzt diesen Server automatisch
  (127.0.0.1:8080 ist bereits die Standard-Adresse) … Einstellungen → Lokal → Speichern."

**Horst selbst:**
- Server-Adresse in dieser Reihenfolge (`src/main.rs:73-77`): Umgebungsvariable `HORST_API_BASE` →
  `local_api_base` aus `<datenordner>/config.json` (`src/config.rs:129`) → Standard
  `http://127.0.0.1:8080`. **Ein Kommandozeilenargument wie `--port` gibt es nicht.**
- Die Sonde des Willkommens-Dialogs ist hart auf `http://127.0.0.1:8080/v1/models` geschrieben
  (`src/ipc.rs:376`) und benutzt `api_base` **nicht**. Läuft der Server auf einem anderen Port,
  meldet der Dialog „kein Server gefunden", obwohl Horst gleich richtig arbeiten würde.
- In der Oberfläche gibt es dafür ein Feld: `local_api_base` (`electron/renderer/app.js:1313` und
  `:1347`, „Einstellungen → Lokal").
- `src/safety.rs:344-348` blockiert für Horsts eigenes Shell-Werkzeug ausdrücklich Befehle, die
  Port 8080 freigalten oder `llama-server` abschießen. Für den Umschalter (Bild-Erzeugung) ist das
  eine Grenze, die beachtet werden muss.

**Beispielzahlen vom Übungsrechner** (nur damit die Tabellen unten nicht leer dastehen — **nicht**
das Zielsystem, für das gebaut wird): RTX 4070 SUPER, Compute-Fähigkeit 8.9 (`sm_89`), Treiber
615.78.08, 12 282 MiB Grafikkartenspeicher, 62 GB Arbeitsspeicher. Laufendes Strata ist ein
**Quellbaum** (`…/strata/Strata-main/engine/strata --serve --pack …/packs/iq3_xxs --native
…/models/IQ3_XXS/…-00001-of-00002.gguf … --max-context 204800 --vision --vram-reserve-mib 1000`),
kein Release-Install.

Drei weitere Messungen, die den Plan angehen:

- **Beispiel für eine Port-Besetzung** (Übungsrechner): `127.0.0.1:8080` gehört dort zu `python`,
  `/health` antwortet `{"service":"strata","max_context":204800,"image_generation":false}`. Der
  Server ist also der Python-Teil von Strata, nicht das Engine-Programm.
- Strata bedient `/v1/chat/completions`, `/v1/models`, `/props` und `/health`; `/v1/embeddings`
  antwortet mit 404 (`…/Strata-main/serve/server.py:6`, `:7773`, `:7791`). Nach E17 ist das
  **ohne jede Folge** — Einbettungen sind in Horst tot. `/props` und `/health` sind trotzdem die
  richtigen Sonden, weil Horsts Verdichtungsschwelle von dort kommt.
- **`zenity` steckt nicht in den pacman-Abhängigkeiten** des Pakets (`electron/package.json`).
  Die Dialoge des bestehenden Skripts fallen auf einem frisch installierten System deshalb aufs
  Terminal zurück.

## 4. Der Ablauf

### Stufe 1-4 — vom Doppelklick bis zum sichtbaren Fenster

Unverändert: Installer-Programm → `pkexec`-Passwort → `pacman -U` → Paket in `/opt/Horst`,
`/usr/bin/horsti`, Desktop-Datei, Icon → erster Start → Willkommensdialog.

**Neu ist, wo die Fragen stehen** (E5, E7): die Auswahl trifft nicht mehr das Terminal-Skript,
sondern das Installer-Fenster, **bevor** der Knopf „Installieren" gedrückt wird. Der Knopf heißt
dann nicht mehr „Installieren", sondern „Einrichten", und der Balken darunter arbeitet die
Auswahl ab.

### Stufe 5 — Paketverwalter

`pacman` wird erkannt, `apt-get` fehlt → **kein Abbruch mehr**. Der Abbruch in Zeile 68 entfällt.

### Stufe 6 — Grafikkarte

Wie bisher: `nvidia-smi` zuerst, bei mehreren Karten nach der Karte fragen, sonst `lspci` nach
PCI-Klasse. Ergebnis: `cuda`, `vulkan` oder `cpu`. Zusätzlich wird die **Architektur** der Karte
geholt (`nvidia-smi --query-gpu=name,compute_cap,driver_version`), weil Strata seine Engine nach
`sm_XX` bzw. `gfxXXXX` aussucht.

Ohne Grafikkarte: keine Engine mit GPU-Angebot, nur der Hinweis, dass Bild-Erzeugung ohne Karte
praktisch nicht stattfindet.

### Stufe 7 — Server-Erkennung (Kernstück, E1)

Nachgeschaut wird vor jeder Installation, und zwar maschinell:

| Gesucht | Woran erkannt |
|---|---|
| llama.cpp | `llama-server` im Server-Ordner, `~/bin/ki-server.sh`, laufender Prozess |
| Strata, Release-Form | `~/.local/share/strata/terminal/current` und `~/.local/bin/strata` |
| Strata, Quellbaum | Ordner mit `engine/strata`, laufender Prozess |
| Ollama (nur erkennen, E14) | `/usr/bin/ollama`, Datenordner `/usr/share/ollama`, systemd-Einheit `ollama.service`; lauscht voreingestellt auf `127.0.0.1:11434` |
| LM Studio (nur erkennen, E14) | Modellordner `~/.lmstudio/models/`; `lms` ist mit dem Programm geliefert (eigener Installationsbefehl nur für die kopflose Fassung `llmster`: `curl -fsSL https://lmstudio.ai/install.sh \| bash`); lauscht voreingestellt auf `localhost:1234` |
| laufender Server überhaupt | Antwort auf `/v1/models` auf einem lauschenden Port; `strata launch --status` |

Daraus vier Fälle:

- **keiner da** → Angebot: llama.cpp **oder** Strata — genau eine (E13).
- **genau einer da** → „diesen benutzen?" **ja** → nichts installieren, nichts aktualisieren
  (E2), direkt zu Stufe 9. **nein** → wie „keiner da", nur für den anderen.
- **beide da** → genau eine davon wird ausgewählt; die andere bleibt unangetastet (E13).
- **ein Server läuft schon, kommt aber aus keiner der Formen** → anzeigen, was da ist, und
  fragen: benutzen oder etwas Neues einrichten.

**Regel für die Engine-Auswahl (E13):** **genau eine** Engine — Radio-Knöpfe, keine
Mehrfachhäkchen. Ohne ausgewählte Engine bleibt der Weiter-Knopf **grau und unbenutzbar**. Eine
gefundene, aber **nicht** gewählte Engine wird nicht angefasst, nicht aktualisiert und Horst nicht
zugeordnet (E2) — sie liegt dann nur ungenutzt auf der Platte.

**Ollama und LM Studio (E14):** diese beiden werden **aufgespürt, aber nie installiert** — kein
Angebot, kein Download, kein Bau, kein Eintrag in der Engine-Auswahl. Gefunden werden sie wie ein
vorhandener Server behandelt: anzeigen, was da ist, und fragen, ob Horst ihn benutzen soll.

- **LM Studio** antwortet auf `localhost:1234` unter anderem auf `/v1/models` und
  `/v1/chat/completions` — genau das, was Horst braucht. Es ist unverändert benutzbar.
- **Ollama** lauscht voreingestellt auf `127.0.0.1:11434`. Belegt ist aus der Dokumentation die
  Kompatibilitäts-Grundlage `/api` und `/v1`; die genaue Route `/v1/models` war auf der gelesenen
  Seite **nicht** belegt. Die Sonde darf das nicht annehmen — sie muss es an dem laufenden Server
  tatsächlich fragen.

### Stufe 8 — Port des laufenden Servers (E3)

Nicht annehmen, sondern herausfinden:

- Strata: `strata launch --status` zeigt die laufende Instanz. Ein Startversuch mit `--no-tui` und
  abweichenden Einstellungen lehnt ab und nennt dabei **laufendes Modell, Port und Einstellungen**.
- Ollama und LM Studio: erst ihre voreingestellten Ports fragen (`127.0.0.1:11434`,
  `localhost:1234`), danach wie unten über die lauschenden Ports.
- llama.cpp und andere: die lauschenden Ports des Nutzers durchgehen und auf jedem `/v1/models`
  fragen; der erste, der antwortet, ist der Server.
- **Kollision auf dem Ziel-Port (E15):** antwortet auf 8080 schon ein Server, wird **dieser**
  benutzt und Horst eingetragen. Die neu eingerichtete Engine wird **installiert, aber nicht
  gestartet** — kein Startbefehl, kein Autostart, kein Anlaufen im Installer.
- **Der Port wird nicht verstellt.** 8080 bleibt 8080. Aus einer Port-Besetzung entsteht niemals
  ein anderer Port.
- **Fund läuft nicht** (installiert, aber bedient keinen Port): **den Nutzer fragen**, was damit
  geschehen soll (E16). Nicht selbst entscheiden, nicht still aktualisieren, nicht einfach starten.
- Der gefundene Wert wird in Horsts Konfiguration geschrieben: `local_api_base` in
  `<datenordner>/config.json`. Ein Horst-Startargument gibt es nicht; die Umgebungsvariable
  `HORST_API_BASE` wäre der Notbehelf.

### Stufe 9 — Engine einrichten

Die beiden Wege sind verschieden lang und verschiedenartig. Das muss im Fenster auch so zu sehen
sein.

**Weg llama.cpp (E18 — Paket, kein Selbstbau):**

1. `pkexec pacman -S --noconfirm llama-cpp` **und** das Backend-Paket zur erkannten Karte:
   `ggml-cuda`, `ggml-vulkan` oder `ggml-hip` (Abschnitt 6.1). Kein Bau, keine Bau-Werkzeuge.
2. `/usr/bin/llama-server` ist damit da, Modellordner `/usr/share/llama/models`, die zwei
   Dienst-Dateien sind dabei.
3. Dem Server wird **von vornherein** die Adresse gegeben, die Horst benutzt:
   `LLAMA_ARG_PORT=8080` in `~/.config/llama/server/environment.conf`. Ohne diese Angabe landet er
   auf seinem eigenen Standard **9931** (Abschnitt 6.1).
4. Start über den Benutzerdienst `llama-server.service` oder über `strata launch`-gleiche
   Rückfrage, je nachdem, was der Nutzer in Stufe 7 angegeben hat.

Der Selbstbau mit `cmake`-Backend-Flag und `~/bin/ki-server.sh` ist aus dem Plan raus — er ist nur
noch das, was das bestehende Skript heute tut (Zeilen 408-412 und 472-506).

**Weg Strata (wir geben ab, E6):**

1. `curl -fsSL https://github.com/Niko1221/Strata/releases/latest/download/install.sh -o
   install.sh && sh install.sh` — wartet auf dessen Ende. Das Skript braucht **kein Root**, legt
   alles im Home ab (`~/.local/share/strata/terminal/<version>`, Verknüpfung `current`,
   `~/.local/bin/strata`), prüft SHA-256 gegen `install-manifest.txt` und die Signatur des Feeds,
   und **entfernt das Ausgepackte wieder**, wenn die Signaturprüfung scheitert.
2. `strata launch` im sichtbaren Fenster. Strata fragt selbst nach Modell, holt beim ersten Mal
   die passende Engine für die Grafikkarte und bereitet das Modell auf. Am Ende steht dort `q`
   mit der Frage, ob im Hintergrund weiterbedient wird oder gestoppt wird.
3. Warten, die **ausgedruckte Adresse** ablesen, dann `/health` und `/v1/models` prüfen.
   Verifikation ist Pflicht, weil die Doku ausdrücklich warnt: „Exit code 0 alone is
   insufficient: launch can finish after downloading a model without starting it when no usable
   engine is available."
4. Adresse in `local_api_base` eintragen.

**Kein Engine-Archiv wird nach der Grafikkarte ausgesucht.** `install.sh` wählt nur nach
Betriebssystem und CPU-Architektur — für uns genau eine Datei. Die Kartenabhängigkeit passiert in
Strata selbst.

### Stufe 10 — Bild-Erzeugung (E4)

Erst nach der Servererkennung, und ohne Bindung an die Engine: Häkchen „Bild-Erzeugung mit
einrichten?". Bei „ja" wird `stable-diffusion.cpp` besorgt und die FLUX-Modelle geladen —
**dafür gibt es kein Arch-Paket** (Suche nach `stable-diffusion`, `diffusion`, `sd-cli`: 0 Treffer),
dieser Zweig ist also der einzige, der im Fenster noch baut oder ein fertiges Programm lädt —
Einzelheiten stehen im FLUX-Entwurf (`2026-11-07-…-design.md`, Abschnitte 3.2 bis 3.8). Der
Umschalter, der später den Sprach-Server anhält, damit die Karte frei wird, ist eine
Laufzeit-Angelegenheit und keine Installations-Abhängigkeit.

### Stufe 11 — Modell

- **Frage: „Ist schon ein Modellordner vorhanden?"** Bei „ja" öffnet sich ein
  Dateiauswahlfenster (`QFileDialog` im Installer-Fenster; das bestehende Skript macht dasselbe
  mit `zenity --file-selection --directory`, Zeile 185-205).
- Bei „nein": **FRAGE: „Eigener Ordner auswählen oder erstellen, oder der Standardordner des
  Programms?"**
  - **Strata** hat einen eigenen Standard: `~/.local/share/strata` (`STRATA_DATA_DIR`,
    voreingestellt auf `${XDG_DATA_HOME:-~/.local/share}/strata`). Ein abweichender Ordner wird nur
    angegeben, wenn er wirklich abweicht — dann über `--data-dir`. Sonst fragt Strata gar nicht.
  - **llama.cpp** hat einen Standardordner **nur über das Paket**: der Systemdienst des Pakets
    `llama-cpp` sagt `--models-dir "%D/llama/models"` → **`/usr/share/llama/models`** (Abschnitt
    6.1). Beim Selbstbau gibt es keinen — das bestehende Skript öffnet das Auswahlfenster bei
    `$HOME` und nimmt `$HOME`, wenn abgebrochen wird (Zeile 185-205).
- **Kein Durchsuchen des Dateisystems.** Die Routine rät keinen Ordnernamen und läuft keine Suche
  über Laufwerke. Gesucht wird `*.gguf` **nur in dem Ordner, der gerade ausgewählt wurde**.
- `*.gguf` im gewählten Ordner sammeln. Sind welche da: fragen, ob eines genommen wird.
- Sind keine da: Angebot. Für llama.cpp die vier Stufen des bestehenden Katalogs. Für Strata
  **nicht** dieser Katalog — Strata wählt Modell und Quantisierung selbst in `strata launch`.
- Vision-Frage nur, wenn ein `mmproj` im Spiel ist.

### Stufe 12 — Start und Abschluss

Startweg einrichten, Server anlaufen lassen, dann eine Zusammenfassung, die sagt, was eingerichtet
ist **und was nicht** (übersprungene Zweige, nicht erreichte Prüfungen).

## 5. Das Installer-Fenster (E5, E7)

Vor dem Knopf: Engine **eine von beiden** (○ llama.cpp ○ Strata, Radio-Knöpfe, E13),
Bild-Erzeugung (Häkchen), Server-Ordner, Modell-Ordner. Nach dem Knopf: ein Balken, der die ausgewählten Zweige
nacheinander abarbeitet.

Vor jeder großen Aktion eine Zeile mit **Größe und Zeitansage**. Die Größen kommen nicht aus
Schätzung, sondern aus den Dateien selbst:

- Strata Terminal: aus `install-manifest.txt` (Zeile `plattform version datei prüfsumme größe`) —
  die installierte Skriptfassung zeigt „Terminal <version> (<MB>)" selbst an.
- Strata Engine und Modell: `strata launch --plan` „lists the model, context, picture setting and
  what would download (0 when everything is here)" — als JSON mit `--output json`.
- llama.cpp-Modelle: die vorhandenen `curl -fsI`-Prüfungen liefern die echten Größen.

Restzeit: aus bereits übertragenen Bytes und verstrichener Zeit, nicht aus einer angenommenen
Geschwindigkeit.

## 6. Belegte Zahlen

Strata, neuste Release **v0.2.12** (42 Dateien in der Release-Mappe):

| Datei | Download | entpackt |
|---|---|---|
| `strata-control-0.1.58-linux-x86_64.tar.gz` (Terminal) | 99 974 029 B ≈ 95 MB | 335 664 485 B ≈ 320 MB |
| `Strata-0.2.12-linux-x86_64.AppImage` (Desktop-App) | 305 072 632 B ≈ 291 MB | — |

Engine-Auswahl nach Kartenarchitektur (Linux x86_64, aus `strata-feed.json`):

| Backend | Variante | Download | entpackt | Treiber mindestens | Architekturen |
|---|---|---|---|---|---|
| cuda | `cuda12` | 905 MB | 1 516 MB | nvidia **575.51** | sm_60, sm_61, sm_70, sm_75, sm_80, sm_86, sm_89, compute_89 |
| cuda | `cuda13` | 689 MB | 1 136 MB | nvidia **580.65** | sm_75, sm_86, sm_89, sm_120, compute_120 |
| hip | `rx6000` | 196 MB | 979 MB | — | gfx1030, gfx1031 |
| hip | `rx7900` | 314 MB | 1 359 MB | — | gfx1100, gfx1101, gfx1102 |
| hip | `rx9070` | 643 MB | 2 366 MB | — | gfx1200, gfx1201 |
| hip | `halo` | 236 MB | 1 056 MB | — | gfx1151 |
| sycl | — | 178 MB | 657 MB | — | intel-arc |

Modellbedarf bei Strata (Doku rechnet **RAM plus Grafikkartenspeicher zusammen**):

| Modell | Speicher | Download |
|---|---|---|
| ISTA-DASLab Q2_0 / IQ2_XS / IQ3_XXS / IQ3_S | 37,6 / 39,2 / 47,0 / 54,8 GB | 66-76 GB für die drei kleineren |
| Coder | rund 32 GB RAM mit passender Karte | — |
| Unsloth UD-IQ4_XS … Q8_0 | 72 bis 136 GB | — |
| Qwen3.6-35B-A3B | 32 bis 52 GB RAM | — |
| DeepSeek V4.1-Flash | 12 GB Karte, 46-64 GB RAM | 191-274 GB, 257 GB Festplatte |

Zusätzlich beim ersten Start: Entwurfsschicht etwa 6 GB (1 GB mehr mit Bildern). Gemessene
Geschwindigkeiten aus der Doku: RTX 5070 12 GB mit 64 GB RAM ≈ 5 Tokens/s bei Code, RTX 3060 12 GB
mit 46 GB RAM ≈ 6-9 Tokens/s.

llama.cpp-Zweig (bestehender Katalog): 2 500 / 5 000 / 9 500 / 22 600 MB Modell, Kontext 32 768 /
65 536 / 65 536 / 102 400.

### 6.1 Arch-Paket `llama-cpp` (in der Paketquelle nachgeschlagen, nicht geschätzt)

| | |
|---|---|
| Paket | `llama-cpp` in **extra**, 0.6.0, Betreuer svenstaro und alucryd |
| Download | 7 590 352 B ≈ 7,2 MB |
| installiert | 18 554 751 B ≈ 18 MB |
| hängt ab von | `ggml`, glibc, libgcc, libstdc++, openssl |
| ersetzt | `llama-cpp-rocm`, `llama-cpp-vulkan` |
| Bau beim Paket | cmake, git, ninja, npm — **nicht** auf dem Zielrechner |

Das Paket baut mit `LLAMA_BUILD_SERVER=ON`, liefert also **`/usr/bin/llama-server`** und zwei
Dienst-Dateien mit:

- **Systemdienst** `llama-server.service`: `ExecStart=/usr/bin/llama-server --models-dir
  "%D/llama/models"` → Modellordner **`/usr/share/llama/models`**, eigener Benutzer `llama`,
  `DynamicUser=yes`.
- **Benutzerdienst** `llama-server.service` (in `/usr/lib/systemd/user/`):
  `ExecStart=/usr/bin/llama-server`, `WantedBy=default.target`, Voreinstellungen aus
  `~/.config/llama/server/environment.conf`.

**Port-Falle, gemessen und nicht vermutet:** `llama-server` hört von sich aus auf **9931**
(`tools/server/README.md`: „port to listen (default: 9931)", Host voreingestellt `127.0.0.1`). Die
Dienst-Dateien des Pakets setzen **keinen** Port. Horst klopft aber auf 8080, und das bestehende
Skript schreibt ausdrücklich `--port 8080` (Zeile 496). Ein Paket-llama.cpp läuft also auf 9931,
wenn ihm nichts gesagt wird — und nach E16 wird ein Port nicht verstellt, weil einer belegt ist.
Was eine neue Einrichtung tun muss, ist deshalb, dem **neuen** Server von vornherein die Adresse zu
geben, die Horst benutzt (`LLAMA_ARG_PORT` in `~/.config/llama/server/environment.conf`), nicht
nachträglich an der Portnummer zu drehen.

**Standard-Modellordner:** `--models-dir` ist eine echte Option von `llama-server` („directory
containing models for the router server", Zeile 231 des README). Für llama.cpp gibt es also
**doch** einen Standardordner, sobald es über das Paket kommt: `/usr/share/llama/models`. Ohne
Paket (selbst gebaut) gibt es ihn nicht.

**Die Backend-Frage ist beim Paket nicht offen, sie ist nur verschoben:** `llama-cpp` hängt an
**`ggml`**, und Archs `ggml` (0.26.0) ist in mehrere Pakete gespalten — `ggml`, **`ggml-cuda`**,
**`ggml-hip`**, **`ggml-sycl`**, **`ggml-vulkan`** — gebaut mit `-DGGML_CUDA=ON`, `-DGGML_HIP=ON`,
`-DGGML_VULKAN=ON`, `-DGGML_SYCL=ON`, `-DGGML_BLAS_VENDOR=OpenBLAS` und
`-DGGML_BACKEND_DL=ON` mit Backend-Ordner `/usr/lib/ggml`. Der Installer sucht also nicht mehr den
Backend-Schalter beim Bau aus, er installiert **das Backend-Paket zur erkannten Karte** dazu.

**Nebenbefund:** `ollama`, `ollama-cuda`, `ollama-rocm`, `ollama-vulkan` stehen ebenfalls in
**extra**. Ein auf Arch installiertes Ollama ist also ein pacman-Paket — die Erkennung in Stufe 7
muss neben den Dateispuren auch `pacman -Q` befragen.

1. **Sonde** (`src/ipc.rs:376`): muss die tatsächlich eingestellte Server-Adresse benutzen statt
   des festen 8080. Sonst meldet der Willkommens-Dialog „kein Server", obwohl einer läuft.
2. **Abbruch in Zeile 68** des Einrichtungsskripts: weg, `pacman`-Zweig dafür.
3. **Trockenlauf-Prüfungen** vereinheitlichen (Zeile 53, 103, 190, 277, 356 auf denselben Maßstab
   wie Zeile 42 und 511).
4. **Frageblock** vom Terminal-Skript in das Installer-Fenster (E9: zweite Seite mit Klickboxen).
   Der Qt-Stub enthält heute weder das Einrichtungsskript noch etwas von Horst.
5. **Ausweich-Option** (Zeile 272, 313-317) entfernen.
6. **Auf keinen Fall direkt `config.json` schreiben.** `is_first_run()` ist nur dann wahr, wenn
   weder `config.json` noch `.welcome_shown` existieren (`src/config.rs:127-130`). Schreibt der
   Installer die Server-Adresse dorthin, erkennt Horst beim ersten Start **keinen Erststart** mehr:
   der Willkommensdialog erscheint nie, und damit fällt auch der Notbehelf-Pfad „erstmal mit
   OpenRouter" weg. Der Installer legt stattdessen einen eigenen Merker im Datenordner ab, den
   Horst beim ersten Start liest und daraus `local_api_base` bildet.
7. **Toter Einbettungs-Code.** `src/api/embeddings.rs` und `embedding_api_base` bedienen einen
   Endpunkt, den Horst nicht mehr braucht (E17). Für den Installer heißt das nur: **kein**
   Einbettungs-Server einrichten, **keine** Warnung im Fenster. Was mit dem toten Code im Backend
   geschieht, ist eine eigene, getrennte Angelegenheit.
8. **Neue Datei, altes Skript bleibt (E19).** Die neue Einrichtung kommt in eine eigene Datei
   `src/horsti_einrichtung.sh`; `src/horsti_llm_server_setup.sh` wird **nicht** überschrieben und
   bleibt als Backup erhalten. Der Qt-Stub `installer/horst-installer.cpp` ist davon ausgenommen —
   er wird erweitert, weil er schon das Paket auf die Maschine bringt; seine heutige Fassung liegt
   unverändert in der Git-Geschichte.

## 8. Zuschauen statt Kopflos-Ablauf

Die Übungsumgebung aus dem alten Entwurf (Abschnitt 4 dort) bleibt die Prüfstelle: ausgepacktes
Paket in einer Übungs-Wurzel, umgebogene `HOME`/`XDG_DATA_HOME`/Workspace/Port, eigene Ordner für
Server und Modelle. Ergänzt um die Antwort-Schalter, damit die Fragen wirklich erscheinen.

Was dabei **nicht** simuliert wird: ein echter Bau von llama.cpp, ein echter Strata-Download und
ein echtes Modell. Diese Zweige werden in der Übung nur angezeigt. Der erste echte Lauf gehört an
einen eigenen Rechner oder an einen ausdrücklich freigegebenen Augenblick.

## 9. Offen — braucht deine Entscheidung

**Alle Punkte sind beantwortet.** Die Weichen haben Antworten als Entscheidungen des Nutzers
(O1→E9, O2→E15, O7/O8/O13→E18, O6 gestrichen durch E17). Der Rest ist von mir festgelegt und steht
in Abschnitt 10, damit er beim Lesen umgestoßen werden kann.

- **O1 beantwortet (E9):** Der Installer zeigt nach dem Druck auf „Installieren" **eine zweite
  Seite mit Klickboxen**. Damit ist die Auswahl im Installer-Fenster, nicht im Terminal. Offen ist
  damit nur noch die Reihenfolge der Arbeit dahinter — erst `pacman -U`, dann die eingerichteten
  Zweige — und wie der Balken auf der zweiten Seite seinen Fortschritt bekommt. Heute gewinnt der
  Stub ihn aus pacmans Zeilenmuster `(n/m) installing x` (`installer/horst-installer.cpp:217-229`);
  für `git clone`, `cmake --build`, `curl` über 20 GB und `strata launch` braucht es ein eigenes
  Fortschrittsprotokoll.
- **O2 beantwortet (E15):** Läuft auf dem Ziel-Port schon ein Server, wird **der** benutzt; die
  neu eingerichtete Engine wird nur installiert, nicht gestartet. Das bestehende Skript schreibt
  unveränderlich `--port 8080` (Zeile 496) — daran ändert sich nichts, weil die Neue gar nicht
  startet. Durch E13 (nur eine Engine) fällt der Fall „zwei neu eingerichtete Server auf einem
  Port" ganz weg.
- **O3 beantwortet (meine Festlegung):** Derselbe Qt-Stub ist das Update-Fahrzeug
  (`build-installer-arch.sh` baut ihn pro Release). Der Assistent läuft **immer** durch — es gibt
  keine Bremse. Auf einer schon eingerichteten Maschine findet das Nachsehen alles vor, und nach E2
  wird nichts davon neu installiert oder aktualisiert: die Seite zeigt die Funde, die Knöpfe sind
  schon richtig gesetzt, und es gibt nichts zu laden.
- **O4 teilweise beantwortet (E16):** ein Fund, der **nicht läuft**, wird dem Nutzer gefragt — der
  Installer entscheidet das nicht. Für die Frage „wie kommt der Server nach einem Neustart wieder"
  gilt: das bestehende Skript sagt ausdrücklich „kein Autostart" und hinterlässt ein manuelles
  `~/bin/ki-server.sh` (Zeile 472-506). Das Paket `llama-cpp` bringt dagegen schon zwei
  Dienst-Dateien mit (System und Benutzer, Abschnitt 6.1) — bei einem Paket-llama.cpp wäre die
  Startfrage vom Paket schon beantwortet. Für Strata und für den Selbstbau bleibt sie offen.

Die übrigen Punkte sind Details, die den Umfang verändern, aber die Richtung nicht drehen:

- **O5 beantwortet (meine Festlegung):** Die Umschalter-Generierung gehört in diesen Plan. Der
  Umschalter ist maschinenspezifisch — die ausgelieferte Fassung kennt nur einen bestimmten
  Strata-Pfad (`src/flux_umschalter.sh:26-35`), und `ensure_umschalter()` (`src/main.rs:64`)
  schreibt sie bei jedem Start über die Datei im Datenordner. Der Installer schreibt sie aus dem,
  was er selbst eingerichtet hat (Engine, Pfade, Startbefehl), und `ensure_umschalter()` greift nur
  noch ein, wenn die Datei fehlt.
- **O6 gestrichen (E17):** Einbettungen sind tot, es gibt nichts zu entscheiden.
- **O7 beantwortet (Nachschlagung, Abschnitt 6.1):** es gibt auf Arch ein fertiges Paket
  **`llama-cpp` in extra** (7,2 MB Download, 18 MB installiert, bringt `/usr/bin/llama-server` und
  zwei Dienst-Dateien). Die Bau-Werkzeuge heißen `cmake`, `glslang`, `spirv-tools`,
  `vulkan-headers`, `opencl-clhpp`, `openblas`, `lapack` — die bräuchte nur der Selbstbau-Weg.
  Damit ist O7 keine Faktenfrage mehr, sondern eine **Wege-Frage**: Paket nehmen oder selbst bauen
  (siehe O13 unten).
- **O8 beantwortet (E5, E18):** Form B heißt, im Fenster wird eingerichtet und geladen. Für
  llama.cpp entfällt der Bau völlig. Gebaut wird nur noch das, wofür es **kein** Arch-Paket gibt —
  die Bild-Erzeugung: in der Paketquelle liefert **kein** Paket `stable-diffusion.cpp` oder
  `sd-cli` (Suche nach `stable-diffusion`, `diffusion`, `sd-cli`: jeweils 0 Treffer).
- **O9 beantwortet (meine Festlegung):** Abbruch mit Meldung, **ein** erneuter Versuch, dann Ruhe.
  Bei Strata ist der Abbruch schon vor Ort geregelt: scheitert die Signaturprüfung, entfernt dessen
  eigenes Skript das Ausgepackte wieder und meldet den Grund (`install.sh:122-126`). Der Installer
  zeigt diese Meldung und erfindet keinen zweiten Anlauf gegen eine fehlgeschlagene Signatur.
- **O10 beantwortet (meine Festlegung):** Beim Einrichten wird nach der FLUX-Fassung gefragt, mit
  den echten Größen daneben (voll 24,6 GB, klein 9,7 GB). Vorgewählt ist die, die in den
  festgestellten Grafikkarten- und Arbeitsspeicher passt.
- **O11 beantwortet (meine Festlegung):** Ja. „Automatisch einrichten" im Willkommensdialog bleibt
  als Notfallweg erhalten und ruft dieselbe Routine auf, die der Installer durchläuft — nicht eine
  zweite, davon abweichende Fassung.
- **O12 beantwortet (meine Festlegung):** Beim Strata-Weg stellt sich die Frage nicht — Strata sucht
  seine Engine beim Start selbst (E6). Fehlt die Architekturerkennung beim llama.cpp-Weg, wird
  **nachgefragt**, welches Backend-Paket genommen wird. Es wird nicht geraten (E16).
- **O13 beantwortet (E18):** llama.cpp kommt als **Paket `llama-cpp`** aus `extra` — 7,2 MB
  Download, 18 MB installiert, `/usr/bin/llama-server` fertig, zwei Dienst-Dateien dabei,
  Standard-Modellordner `/usr/share/llama/models`, Aktualisierung über pacman, kein Bau. Der
  Selbstbau ist damit aus dem Plan raus; er ist nur noch das, was das bestehende Skript heute tut.
  Einzige neue Pflicht: dem Server von vornherein die Adresse mitgeben (`LLAMA_ARG_PORT` in
  `~/.config/llama/server/environment.conf`), weil er ohne Angabe auf **9931** landet.

## 10. Als meine Entscheidungen markiert (nicht vom Nutzer gesagt)

- **Zu E15, Randfall:** ein fremder Dienst auf 8080, der nicht auf `/v1/models` antwortet, ist
  **kein** Server. Es wird **kein anderer Port ausgesucht** — der Fund wird angezeigt und der
  Nutzer wird gefragt (E16).
- **„Vorhandenen Server benutzen" zählt als Engine-Auswahl** im Sinne von E13. Sonst gäbe es im
  Fall „es läuft schon einer, aus keiner bekannten Form" keinen Weg, die Regel zu erfüllen.
- **Reihenfolge auf der Klickbox-Seite:** die Engine-Klickbox (Strata / llama.cpp) **vor** der
  Ordnerfrage. Begründung: die Antwort auf die Ordnerfrage hängt an der Engine — Strata hat einen
  Standardordner, llama.cpp nicht (E12). Der Nutzer hatte die Ordnerfrage vor die Engine-Wahl
  gesetzt; diese Umstellung ist mein Vorschlag, nicht seine Ansage.

- Erkennungsmerkmale in Stufe 7 so, wie in der Tabelle stehen — abgeleitet aus `install.sh` und den
  Paket- und Programmpfaden der jeweiligen Anbieter.
- Engine-Variante bei Strata: die neueste, deren Architektur-Liste die Karte enthält und deren
  Treiberminimum erfüllt ist. Beispiel (sm_89, Treiber 615.78.08): **beide** CUDA-Varianten wären
  zulässig, die Regel entscheidet sich für `cuda13`.
- Antworten des Installer-Fensters in einer Datei im Datenordner ablegen und vom Skript lesen
  lassen.
- Nach einem gefundenen Server `local_api_base` in `config.json` schreiben, statt
  `HORST_API_BASE` zu setzen.
- Strata-Verifikation über `/health` **und** `/v1/models`, nicht über den Rückgabewert.
- Größenangaben im Fenster aus `install-manifest.txt`, `strata-launch --plan` und `curl -fsI`,
  Restzeit aus übertragenen Bytes und verstrichener Zeit.
- Reihenfolge der Stufen 5-12, so wie aufgeschrieben.
- **Strata-Start in einem echten Terminalfenster**, nicht als Kindprozess des Qt-Fensters.
  `strata launch` ohne `--no-tui` ist ein Vollbild-Programm; ein Qt-Kindprozess hat kein
  kontrollierendes Terminal. Nicht-interaktiv ginge nur mit `--yes --no-tui` — und dann müsste der
  Installer Familie, Modell und Kontext selbst wählen, was E6 ausschließt. Benutzt wird die
  vorhandene Versuchskette `src/terminal_launch.rs`: `gnome-terminal`, `mate-terminal`,
  `xfce4-terminal`, `konsole`, …, `x-terminal-emulator` (Zeilen 20-28). Auf einer nackten
  Arch-Installation kann **keines** davon vorhanden sein — der Installer braucht dann einen eigenen
  Terminal-Start oder einen Ersatzbildschirm im Qt-Fenster.
- **Merkerdatei statt `config.json`** für die gefundene Server-Adresse (Begründung in Abschnitt 7.6).
- **Erhöhte Rechte über ein zweites `pkexec`** für die Pakete, die von der Karte abhängen
  (`ggml-cuda` / `ggml-vulkan` / `ggml-hip`) — nicht über das Paketmanifest von Horst. Sonst
  bekäme jeder, der Horst installiert, das CUDA-Paket mit, auch ohne CUDA-Karte. `sudo` in einem
  Fenster ohne Terminal hat kein TTY und schlägt fehl.

- **Update ohne Bremse (O3):** der Assistent läuft immer, findet aber alles vor und installiert
  nach E2 nichts neu.
- **Umschalter wird vom Installer geschrieben (O5)** aus dem, was er eingerichtet hat;
  `ensure_umschalter()` füllt nur noch eine fehlende Datei.
- **Abbruch (O9):** Meldung, ein Versuch, dann Ruhe.
- **FLUX-Fassung wird gefragt, vorgewählt nach dem festgestellten Speicher (O10).**
- **„Automatisch einrichten" bleibt als Notfallweg (O11)** und ruft dieselbe Routine.
- **Karte ohne Architekturerkennung (O12):** Strata sucht selbst; bei llama.cpp wird nach dem
  Backend-Paket gefragt.

## 11. Quellen der Recherche

- `github.com/Niko1221/Strata` README (Installationswege, Hardware-Listen, Startbefehle,
  Modellanbieter)
- `…/releases/latest/download/install.sh` (141 Zeilen, selbst gelesen)
- `…/releases/latest/download/install-manifest.txt` und `strata-feed.json` (Größen, Prüfsummen,
  Engine-Auswahl nach Architektur und Treiber)
- GitHub-API-Auflistung der Release-Mappe v0.2.12 (42 Dateien)
- `github.com/Niko1221/Strata/blob/main/docs/AI_SETUP.md` (Start ohne Rückfragen, `/health`,
  `/v1/models`, Standardport 8080, Warnung zum Rückgabewert)
- `…/docs/TERMINAL_LAUNCH.md` (`--port N`, `--plan`, `--status`, `--stop`, `q` für
  Hintergrundbetrieb, `--no-tui`-Ablehnung nennt laufendes Modell und Port)
- `…/docs/MODELS.md` (Speicherbedarf, Downloads, gemessene Geschwindigkeiten)
- Repo-Inhalt der obersten Ebene (`docs/`, `serve/`, `strata.py`, `setup.sh`)
- Ollama: `docs.ollama.com/linux` (`/usr/bin/ollama`, `/usr/share/ollama`,
  `/etc/systemd/system/ollama.service`), `docs.ollama.com/faq` („binds 127.0.0.1 port 11434 by
  default", `OLLAMA_HOST`), `docs.ollama.com/api` (Grundlagen `/api` und `/v1`)
- LM Studio: `lmstudio.ai/docs/app/system-requirements` („distributed as an AppImage"),
  `lmstudio.ai/docs/cli` (`lms` liefert mit dem Programm, `lms daemon …`),
  `lmstudio.ai/docs/api/openai-api` (`http://localhost:1234/v1`, `/v1/models`, `/v1/embeddings`),
  `lmstudio.ai/docs/app/advanced/import-model` (`~/.lmstudio/models/`),
  `lmstudio.ai/docs/developer/core/headless` (`llmster`-Installationsbefehl)
- Arch-Paketquelle: `archlinux.org/packages/search/json/?q=…` (`llama-cpp` in extra, `ollama`,
  `ollama-cuda`, `ollama-rocm`, `ollama-vulkan`, `cmake`, `glslang`, `spirv-tools`,
  `vulkan-headers`, `opencl-clhpp`, `openblas`, `lapack`) und
  `gitlab.archlinux.org/archlinux/packaging/packages/llama-cpp/-/raw/main/PKGBUILD` nebst den zwei
  `llama-server*.service`-Dateien und `…/packages/ggml/-/raw/main/PKGBUILD` (0.26.0, aufgespalten
  in `ggml`, `ggml-cuda`, `ggml-hip`, `ggml-sycl`, `ggml-vulkan`)
- `github.com/ggml-org/llama.cpp` `tools/server/README.md` (`--port` voreingestellt **9931**,
  `--host` voreingestellt `127.0.0.1`, `--models-dir`)
- Horst-Quelltext: `installer/horst-installer.cpp`, `src/horsti_llm_server_setup.sh`,
  `src/main.rs`, `src/config.rs`, `src/ipc.rs`, `src/safety.rs`, `electron/renderer/app.js`
- Beispielwerte vom Übungsrechner (nicht das Zielsystem): `nvidia-smi`, `free`, Befehlszeile eines
  dort laufenden Strata
