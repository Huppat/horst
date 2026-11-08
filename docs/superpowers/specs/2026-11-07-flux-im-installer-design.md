# FLUX-Bild-Erzeugung im Installationsablauf — Entwurf

Stand: 07.11.2026, überarbeitet nach Builder-Prüfung · geplante Version: 0.1.252 ·
Zustand: **Entwurf, noch nicht freigegeben**

## 1. Warum das gemacht wird

Horst kann auf diesem Rechner schon Bilder rechnen (FLUX.2 Klein 9B über stable-diffusion.cpp,
aufgerufen durch `flux-umschalter.sh`). Dieses Wissen steckt aber nur in Dateien auf diesem
Rechner. Ein Nutzer, der Horst zum ersten Mal installiert, bekommt die Bild-Erzeugung nicht
angeboten — weder beim Installieren noch beim Einrichten. Das soll sich ändern: Die
Bild-Erzeugung wird bei der Einrichtung **genau so abgefragt** wie das Sehmodell, und bei "Ja"
werden Engine und Modelle mit eingerichtet.

## 2. Ist-Zustand (geprüft, nicht vermutet)

### 2.1 Installations-Ebene (root)

`build-installer-arch.sh` baut: `cargo build --release` → electron-builder pacman-Paket →
Qt6-Programm `installer/build/horst-installer-stub` + Paket + 64 Byte Footer →
`electron/dist/Horst-Installer-<VERSION>`.

Das Qt-Fenster (`installer/horst-installer.cpp`, 425 Zeilen) stellt **keine einzige Frage**.
Es zeigt Text, einen Knopf "Installieren", wartet auf das Systempasswort (`pkexec`) und ruft
`pacman -U --noconfirm` mit vier eng gefassten `--overwrite`-Mustern. Nach dem Paket läuft
`electron/build/after-install.sh` (Symlink `/usr/bin/horsti`, chrome-sandbox-Rechte,
AppArmor-Profil, `session.slice`-Gewichte).

**Folge:** In dieser Ebene ist kein Platz für eine Modellfrage. Sie würde vor dem Download
eines 25-GB-Modellpakets als root landen, ohne Zielordner-Entscheidung des Nutzers.

### 2.2 Einrichtungs-Ebene (erster Start, normaler Nutzer)

Willkommensdialog (`electron/renderer/app.js:116-182`, drei Knöpfe) → Knopf "Automatisch
einrichten" sendet `run_llm_server_setup` → `src/llm_server_setup.rs` schreibt
`src/horsti_llm_server_setup.sh` in den Datenordner und startet ihn sichtbar im Terminal.

Das Skript (541 Zeilen) ist die Stelle, wo Modelle abgefragt werden:

| Abschnitt | Inhalt |
|---|---|
| 0 | Umgebung — **bricht ab, wenn `apt-get` fehlt** (Zeile 68: "unterstützt nur Debian/Ubuntu/Mint") |
| 1 | Hardware: alle GPUs einsammeln (`nvidia-smi -L` + `lspci`), bei mehreren Karten **nach der Karte fragen**, daraus `BACKEND = cuda \| vulkan \| cpu`, plus VRAM/RAM |
| 2 | Zielordner wählen |
| 3 | Modellwahl: vier Größen **oder ein schon vorhandenes Modell** (Zeile 252 sammelt `*.gguf` im Modellordner). Zeile 272 bietet zusätzlich an, die Server-Beschaffung außerhalb dieses Skripts zu erledigen — diese Wahl beendet das Skript mit `finish 0` (Zeile 313-317) |
| **3a** | Vision-Rückfrage — **nur wenn ein MMproj verfügbar ist** (`if [ -n "$MMPROJ_FILE" ]`, Zeile 355; ein MMproj gibt es nur für die 35B-Stufe oder ein vorhandenes Modell mit `mmproj-*`). Standardantwort `n`, Terminal-`read` (Zeile 366) |
| 4 | URL-Prüfung (`curl -fsI`) und Plattenplatz |
| 5 | Build-Abhängigkeiten (`apt-get`), llama.cpp klonen (`git clone --depth 1`), `cmake` mit Backend-Flag, bauen |
| 6 | Modell und MMproj herunterladen (`curl -fL -C -`) |
| 7 | Startskript `~/bin/ki-server.sh` (kein Autostart) |
| 8 | Server **starten** (`nohup … & disown`, Zeile 515) und prüfen — **nichts beendet ihn wieder** |
| 9 | Zusammenfassung |

Entwickler-Schalter sind da (Zeilen 15-19): `HORSTI_LLMSETUP_DRYRUN=1`,
`HORSTI_LLMSETUP_TEST=cuda|vulkan|cpu`, `_VRAM_MB`, `_RAM_MB`, `_INSTALL_DIR`, `_MODEL_DIR`.

**Wichtig für die Übung:** Der Trockenlauf stellt **keine Fragen**. Er erzwingt GPU-Index 0
(Zeile 103), Modellstufe (Zeile 277), Zielordner `$HOME` (Zeile 190) und **überspringt die
Vision-Frage ausdrücklich** (Zeile 356-357). Wer im Trockenlauf Antworten durchspielen will,
braucht Antwort-Schalter — siehe 4.2.

### 2.3 Der Umschalter und sein Konflikt

`src/flux_umschalter.sh` kennt feste Pfade **dieses** Rechners: Strata-Ordner
`/mnt/A0541EE5541EBDCA/home/hubi/strata/Strata-main`, Serverprozess
`Strata-main/serve/server.py`, Engine-Kinder `strata-host`/`strata-vision`, Port 8080, und die
private FLUX-Startdatei `/home/hubi/Schreibtisch/start-flux2-klein-9b.sh`. Auf einem frisch
eingerichteten Rechner gibt es nichts davon — dort hat das Einrichtungsskript gerade
`llama-server` und `~/bin/ki-server.sh` gebaut.

Der Umschalter ruft `sd-cli` **nie selbst** auf; er gibt an die private Startdatei weiter. Deren
tatsächlicher `sd-cli`-Aufruf (geprüft) enthält: `--diffusion-model`, `--vae`,
`--vae-format flux2`, `--vae-tiling`, `--llm`, `--offload-to-cpu`, `--max-vram -1`, `-H`, `-W`,
`--cfg-scale 1.0`, `--steps`, `--seed -1`, `--batch-count`, `--sampling-method euler`,
`--flash-attn off,diffusion=on`, `-p`, `-o` — und bei Vorlage `--init-img` plus `--strength`.
Die Fertigerkennung des Umschalters hängt genau an zwei Dingen: der sd-cli-Meldung
`N/N images saved` im Log und daran, dass der Launcher `sd-cli` im Vordergrund laufen lässt
und erst danach exitet. Fehlt einer dieser Zusammenhänge, erkennt der Umschalter "fertig" nie
und die Stillstands-Uhr (300 s) würgt gesunde Läufe ab.

**Konflikt, den der Plan lösen muss:** `src/main.rs:64` ruft `flux_umschalter::ensure_umschalter()`
bei **jedem** Start, und das schreibt die Strata-Fassung bedingungslos nach
`<datenordner>/flux-umschalter.sh` — ohne Marker, ohne Prüfen. Eine vom Einrichtungsskript
erzeugte Fassung am selben Pfad würde beim nächsten Start überschrieben.

## 3. Was dazukommt

### 3.1 pacman-Zweig im Einrichtungsskript (Abschnitt 0 und 5)

Abschnitt 0 erkennt künftig `apt-get` **oder** `pacman` und merkt sich den Paketverwalter.
Abschnitt 5 setzt die Build-Abhängigkeiten daraus zusammen:

| Backend | Debian/Ubuntu (heute) | Arch/CachyOS (neu) |
|---|---|---|
| Basis | `build-essential cmake git libcurl4-openssl-dev` | `base-devel cmake git` |
| cuda | (CUDA über NVIDIA-Repo, siehe `horsti_nvidia_setup.sh`) | `cuda` |
| vulkan | `libvulkan-dev glslang-tools` | `vulkan-icd-loader glslang` |

`sudo` bleibt der einzige elevated Aufruf.

### 3.2 Neue Frage: Abschnitt 3b "Bild-Erzeugung mit einrichten?"

**Abschnitt 3b wird eine eigene Abschnittsstufe nach 3a — nicht in den `if`-Block der
Vision-Frage hinein.** Sonst hinge die Bild-Erzeugung an der Modellstufe (MMproj gibt es nur
bei 35B) und wäre bei 4B/8B/14B gar nicht erreichbar.

**Abgefragt wie die Modellwahl** (so wie es gesagt wurde: "genauso abgefragt wie die anderen
Modelle"): Zenity-Radioliste wie in Zeile 279-288, Terminal-`read` nur als Fallback, wenn kein
Zenity da ist. Standardantwort **N**.

Nebenbei aufgefallen, nicht Teil dieses Plans: die Vision-Frage 3a hat als einzige Auswahlstelle
keinen Zenity-Zweig (Zeile 358 nur `[ -t 0 ]`) — sie erscheint deshalb als einziger Text im
Terminalfenster, während Grafikkarte, Ordner und Modell als Dialoge erscheinen. Ob das angeglichen
wird, ist eine eigene Entscheidung.

```
Zusätzlich zur Text-Ausgabe kann Horst Bilder rechnen lassen (FLUX.2 Klein 9B).
Dafür kommen eine zweite Engine und Modelle dazu:
  ~9 GB  (kleine Modellfassung)   bis   ~25 GB (volle Modellfassung, wie auf diesem Rechner in Gebrauch)
Während eines Bildes ist der Text-Server nicht erreichbar (beide brauchen die Grafikkarte allein).
Bild-Erzeugung mit einrichten? [j/N]
```

- Die genannten Größen sind die tatsächlichen Downloadgrößen aus 3.4, nicht die Ordnergröße
  eines vorhandenen Modellordners.
- **Angebote nur, wenn eine GPU erkannt wurde** (`cuda` oder `vulkan`). Ohne GPU (`cpu`) wird
  nicht angeboten, sondern nur ein Satz: "Bild-Erzeugung ist ohne Grafikkarte sehr langsam —
  sie kann später nachgerüstet werden." Begründung: alle gemessenen Zeiten und die
  GPU-Freigabe-Logik des Umschalters sind GPU-Praxis.
- **Nur auf Wegen, die einen Server bauen.** Wer im Modellmenü die Ausweich-Option wählt (Server
  außerhalb dieses Skripts besorgen), beendet das Skript vorher (`finish 0`, Zeile 313-317): es
  entsteht kein `llama-server`, kein `~/bin/ki-server.sh`, also gibt es nichts, was der Umschalter
  anhalten und wieder anlaufen lassen könnte. Dort wird die Frage nicht gestellt. Für den
  Strata-Weg (3.10) gilt dasselbe Kriterium: gebaut wird nur, wenn das Skript den Server selbst
  einrichtet.
- Antwort wird in `FLUX_ELIGIBLE` gemerkt und in Abschnitt 9 gezeigt.

**Keine zusätzliche Hardwarefrage.** Abschnitt 1 hat GPU, Backend und VRAM schon ermittelt
(auch die Auswahl bei mehreren Karten). FLUX nutzt genau dieses `BACKEND` weiter — cuda für
NVIDIA, vulkan für AMD. AMD/NVIDIA wird also nicht noch einmal gefragt.

### 3.3 Abschnitt 5b: Engine bauen (nur bei "Ja")

`stable-diffusion.cpp` in den Server-Ordner, idempotent wie llama.cpp — **aber mit
Untermodulen**, denn `ggml` liegt dort auf einem eigenen Branch (`sd.cpp`), `thirdparty/cutlass`
wird für den CUDA-Build gebraucht (`.gitmodules`, `docs/build.md`):

```
git clone --recursive --depth 1 <repo>            # beim ersten Mal
git -C … pull --ff-only && git -C … submodule update --init --recursive --depth 1   # danach
```

`cmake` mit den **echten Optionsnamen dieser Engine** (`CMakeLists.txt:88-94`):

| erkanntes BACKEND | cmake-Option |
|---|---|
| cuda | `-DSD_CUDA=ON` |
| vulkan | `-DSD_VULKAN=ON` |
| cpu | nicht angeboten (siehe 3.2) |

Belegt durch den hier laufenden Build (`build/CMakeCache.txt`: `SD_CUDA:BOOL=ON`,
`SD_VULKAN:BOOL=OFF`). ROCm (`SD_HIPBLAS`) wird nicht automatisiert — dasselbe bewusste
Zurückhalten wie bei llama.cpp (Zeile 145-152). Zielbinary:
`<server-ordner>/stable-diffusion.cpp/build/bin/sd-cli`.

### 3.4 Abschnitt 6b: FLUX-Modelle laden (nur bei "Ja")

Quellen am 07.11.2026 per HEAD-Request geprüft. Die in der Engine-Doku (`docs/flux2.md`)
genannten Repos sind **teilweise unbrauchbar**:

| Datei | Quelle | Größe | geprüft |
|---|---|---|---|
| `flux-2-klein-9b-Q6_K.gguf` | `huggingface.co/unsloth/FLUX.2-klein-9B-GGUF` | 7,9 GB | 302 → Download möglich |
| `flux-2-klein-9b-Q6_K.gguf` | `huggingface.co/leejet/FLUX.2-klein-9B-GGUF` (Doku-Vorschlag) | — | **404**, dieses Repo hat nur Q4_0 und Q8_0 |
| `qwen_3_8b.safetensors` (Textencoder, volle Fassung) | `huggingface.co/Comfy-Org/flux2-klein-9B` → `split_files/text_encoders` | 16,4 GB | 307 → Download möglich |
| `qwen_3_8b_fp8mixed.safetensors` (Textencoder, kleine Fassung) | ebenda | 1,5 GB | 307 → Download möglich |
| `flux2-vae.safetensors` | `huggingface.co/Comfy-Org/flux2-klein-9B` → `split_files/vae` | 0,34 GB | 307 → Download möglich |
| VAE alternativer Vorschlag `black-forest-labs/FLUX.2-dev` | — | — | **401**, nur mit HF-Konto und Lizenzannahme — für einen automatischen Download unbrauchbar |

Damit sind die Downloadgrößen: **volle Fassung 7,9 + 16,4 + 0,34 ≈ 24,6 GB**,
**kleine Fassung 7,9 + 1,5 + 0,34 ≈ 9,7 GB**. (Die früher genannten "31 GB" waren die
Ordnergröße dieses Rechners — die zählt die VAE doppelt und beide Textencoder.)

- Vor dem Download wie Abschnitt 4: `curl -fsI` pro Datei, Plattenplatz prüfen, Abbruch mit
  klarer Meldung statt halbfertigem Ordner. `curl -fL -C -` (fortsetzbar).
- **Modelle kommen in einen Unterordner** `<modellordner>/flux-2-klein-9b/` mit
  `diffusion/`, `text_encoders/`, `vae/` — genau wie auf diesem Rechner. Grund: Abschnitt 3
  sammelt Modellvorschläge mit `find "$MODEL_DIR" -maxdepth 1 -iname "*.gguf"`
  (Zeile 252). FLUXs Diffusionsmodell ist ein `.gguf` — flach abgelegt würde das
  Einrichtungsskript beim zweiten Lauf ein Bildmodell als **Sprachmodell** vorschlagen.
- Welche Fassung ausgeliefert wird, ist offen (6.1). Die kleine Fassung ist auf diesem Rechner
  **nicht getestet**: ob `qwen_3_8b_fp8mixed.safetensors` mit `sd-cli` dasselbe Bild liefert,
  muss mit einem Bildervergleich geprüft werden, bevor sie ausgeliefert wird.

### 3.5 Abschnitt 7b: Umschalter für **diesen** Rechner

Kernpunkt für echte Neue-Installer-Nutzer, und der größte Einzelpunkt des Plans. Der
Umschalter muss aus dem gebaut werden, was das Einrichtungsskript gerade eingerichtet hat:

- `sd-cli`-Pfad und die drei Modelldateien (aus 5b/6b)
- Wie der Text-Server beendet und wieder gestartet wird: `~/bin/ki-server.sh` und sein
  Prozess — statt der Strata-Pfade dieses Rechners
- Ausgabedordner `~/Bilder/KI/flux`
- **Der generierte Umschalter ruft `sd-cli` selbst auf** (mit dem Flagsatz aus 2.3), weil auf
  einem fremden Rechner keine private Startdatei existiert und eine private Startdatei nicht
  zum Programm gehört. Die Fertigerkennung bleibt dieselbe: `N/N images saved` im Log,
  Stillstands-Uhr, Prozessprüfung.

Der auf diesem Rechner vorhandene Umschalter (Strata-Pfade, private Schreibtisch-Startdatei)
bleibt unberührt. **Wie verhindert wird, dass Horst ihn oder eine generierte Fassung
überschreibt, ist offen (6.2)** — siehe Konflikt in 2.3.

### 3.6 Abschnitt 6c: Testbild — **vor** dem Serverstart

Abschnitt 8 hinterlässt einen laufenden Text-Server (`nohup … & disown`, Zeile 515), nichts
beendet ihn. Ein Testbild nach Abschnitt 8 rechnete gegen eine volle Karte. Deshalb:

**Reihenfolge im Skript: 5b (Engine) → 6b (Modelle) → Testbild → 7 (ki-server.sh) →
8 (Server starten).** So läuft beim Testbild kein Text-Server, und das Einrichtungsskript
braucht dafür keine Stop/Start-Mechanik. Der Umschalter (7b) bekommt die Stop/Start-Logik
dennoch, weil sie zur Bildrechnung im Alltag gehört.

Testbild: 1024×1024, 4 Steps (~22 s auf diesem Rechner). Fehlschlag ist kein Abbruch — die
Zusammenfassung meldet "Engine gebaut, Testbild fehlgeschlagen" und nennt den Logpfad.

### 3.7 Merker, damit Horst weiß, dass es die Bild-Erzeugung gibt

`FLUX_ELIGIBLE` ist eine Shell-Variable innerhalb eines Skriptlaufs — danach weiß niemand mehr,
ob bejaht, abgelehnt oder nie eingerichtet. Der Plan schreibt deshalb beim erfolgreichen
6b/7b eine kleine Merkerdatei in den Datenordner:

```
<datenordner>/flux_eingerichtet.json   →  { "sd_cli": "…", "modelle": "…", "seit": "…" }
```

Horst prüft diese Datei, bevor er Bilderaufträge annimmt, und sagt dem Nutzer beim Fehlen:
"Bild-Erzeugung ist auf diesem Rechner nicht eingerichtet — das Einrichtungsskript kann sie
nachrüsten." Die Skill-Anleitung bleibt statischer Text und entscheidet nichts.

### 3.8 Skill-Anleitung mitziehen

`src/skills/flux-umschalter.md` (im Repo eingebettet) bekommt den Hinweis, dass die
Bild-Erzeugung nur existiert, wenn sie eingerichtet wurde, und dass Horst dann nicht selbst
Engine oder Modelle besorgen soll.

**Grenze:** `ensure_default_skills()` schreibt nur, wenn die Datei fehlt — vorhandene
Anleitungen werden nie überschrieben (Modulzusage: Nutzer-Änderungen bleiben erhalten). Der
neue Text wirkt also nur bei Frischinstallationen. Bestehende Installationen behalten ihre
Fassung; verlässlich ist deshalb der Merker aus 3.7, nicht der Text.

### 3.9 Trockenlauf-Schalter im Installer-Programm (Entscheidung des Nutzers)

Der Qt-Stub (`installer/horst-installer.cpp`) kann heute nur echt installieren. Damit sein
Ablauf in der Übung **angesehen** werden kann, ohne das System anzufassen, bekommt er
`HORST_INSTALLER_DRYRUN=1`:

| | echt (heute) | Trockenlauf (neu) |
|---|---|---|
| Fenster, Text, Knopf "Installieren" | ja | **unverändert** — dasselbe Fenster, derselbe Text |
| Footer am Dateiende lesen, Paketgröße und Version prüfen | ja | **ja, unverändert** — das ist der Teil, der geprüft werden soll |
| Passwort (`pkexec`) | ja | **entfällt** |
| Paket nach `/var/tmp/horst-<version>-installer.pkg.tar.zst` | ja | nach `<übungs-wurzel>/var/tmp/…` |
| `pkexec pacman -U --noconfirm` mit vier `--overwrite`-Mustern | ja | **stattdessen:** `bsdtar -xf <paket> -C <übungs-wurzel>` — dieselben Dateien, in der Übungs-Wurzel statt im System |
| `after-install.sh` | ja | wird nicht ausgeführt, es wird angezeigt, was es täte |
| Exit 126/127 (Passwort abgebrochen) | ja | unverändert möglich (Knopf abbrechen) |

**Ehrlicher Punkt dabei:** die Fortschrittsanzeige gewinnt der Stub aus der pacman-Ausgabe
(Muster `(n/m) installing x`). Im Trockenlauf gibt es kein pacman — die Anzeige muss dann pro
ausgepackter Datei zählen. Das ist der einzige Teil, der im Trockenlauf **anders** funktioniert
als im echten Lauf, und muss beim Prüfen ausdrücklich verglichen werden.

### 3.10 Engine-Auswahl beim Einrichten: llama.cpp **oder Strata**

**Entscheidung des Nutzers (7.11.2026):** Strata steht bei der Installation als KI-Server zur
Auswahl. llama.cpp bleibt der andere Weg. Andere Server werden nicht angeboten; die
Ausweich-Option im Modellmenü (Zeile 272) und ihr Abbruch-Zweig (Zeile 313-317) entfallen.

Was das vom Skript verlangt:

1. **Erst prüfen, dann fragen.** Vor jeder Installation wird nachgeschaut, was schon eingerichtet
   ist — ein `llama-server` (Datei im Server-Ordner, Prozess, `~/bin/ki-server.sh`) oder ein
   Strata (Ordner mit `engine/strata`, laufender Prozess). Ist etwas vorhanden: fragen, ob dieses
   genommen oder das andere eingerichtet werden soll. Ist nichts vorhanden: beide anbieten.
2. **Keine Intelligenz dahinter.** Auswahl und Installation trifft das Skript durch Nachschauen
   und Antworten, nicht das Modell.
3. **Beide landen auf Port 8080**, weil Horsts Sonde fest auf `127.0.0.1:8080/v1/models`
   geschrieben ist (`src/ipc.rs:376`).

**Belegt über Strata auf diesem Rechner:** es läuft nicht als installiertes Paket, sondern aus
einem Quellbaum — der laufende Prozess ist
`<stratabaum>/engine/strata --serve --pack <strata-daten>/pack…` (PID beim Prüfen 470489,
10 040 MiB auf der GPU). Ein `strata`-Eintrag in `PATH` existiert nicht.

**Noch nicht recherchiert — darum steht hier bewusst noch kein Strata-Installationsablauf:**

- offizielles Installationsverfahren (Release-Skript, AppImage oder Quellbau mit `cmake`) und die
  dazugehörigen Befehle
- welche Backend-Schalter Strata für NVIDIA und für AMD setzt, und welches Backend auf dieser
  Karte das richtige ist
- wie Strata Modelle bezieht (Pack-Datei, Ordner, Download-Quellen) und wie ein vorhandenes
  GGUF-Modell darin landet
- woran ein lauffähiger Strata-Server maschinell zu erkennen ist (Datei, Prozessname, Antwort auf
  `/v1/models`)
- wie der Start nach dem Einrichten dauerhaft gemacht wird (Startskript wie `~/bin/ki-server.sh`,
  Autostart, oder Dienst)

Das ist der Grund, warum 3.10 hier eine Forderung ist und noch keine Bauanleitung.



Ausgangspunkt: Horst ist hier installiert und in Benutzung. Die Übung soll zeigen, was passiert,
wenn Horst auf diesem Rechner **zum ersten Mal** installiert würde — jede Stufe sichtbar, nichts
am System geändert. Es wird kein pacman ausgeführt, nichts installiert, nichts heruntergeladen,
keine GPU benutzt.

### 4.1 Was eine echte Erinstallierung auf diesem Rechner durchläuft

| Stufe | Was wirklich passiert | Beleg |
|---|---|---|
| **1. Installer-Programm** `Horst-Installer-<VERSION>` | Qt-Fenster mit Text und Knopf "Installieren" → `pkexec`-Passwort → der Footer am Dateiende verrät das angehängte Paket, es wird nach `/var/tmp/horst-<version>-installer.pkg.tar.zst` gepackt → `pkexec pacman -U --noconfirm` mit vier eng gefassten `--overwrite`-Mustern | `installer/horst-installer.cpp`, `build-installer-arch.sh` |
| **2. Das Paket landet im System** | `/opt/Horst/*` (Electron-App, darin `resources/horst` = Rust-Backend), `/usr/bin/horsti`, `/usr/share/applications/horsti.desktop`, Icon; danach `after-install.sh` (Symlink, `chrome-sandbox` 4755, mime-/desktop-Datenbank, AppArmor-Profil, `session.slice`-Gewichte) | Paketinhalt geprüft: `bsdtar -tf electron/dist/horst-0.1.250.pacman` → genau diese Pfade; `/opt/Horst` hier vorhanden (7.11., 13:47) |
| **3. Erster Start** | Nutzer klickt das Desktop-Symbol → Electron-UI startet das Backend (`app.isPackaged` → `resources/horst`, sonst `../target/release/horst`) → `is_first_run()` (kein `config.json`, kein `.welcome_shown`) → **Willkommensdialog** mit drei Knöpfen | `electron/main.js:24-27`, `src/config.rs:129`, `src/ipc.rs:365-383`, `electron/renderer/app.js:116-185` |
| **4. "Automatisch einrichten"** | IPC `run_llm_server_setup` → Backend schreibt `horsti_llm_server_setup.sh` in den Datenordner und öffnet ein Terminalfenster → **dort stehen alle Modellfragen** (Grafikkarte, Ordner, Modellstufe, Vision) | `src/llm_server_setup.rs:31-34`, `src/terminal_launch.rs:12` |
| **5. Bauen, Laden, Serverstart** | llama.cpp bauen, Modell laden, `~/bin/ki-server.sh`, Server an | Abschnitte 5-8 des Skripts |

**Die FLUX-Frage gehört in Stufe 4**, nicht in den Qt-Installer — genau wie die Modellfragen dort
nicht gestellt werden. Der Qt-Installer stellt heute gar keine Frage.

### 4.2 Was davon in der Übung nachgebildet werden kann

| Stufe | Machbar? | Wie |
|---|---|---|
| 1 Installer-Fenster | **ja, durch den Trockenlauf-Schalter** (Entscheidung des Nutzers, Aufbau in 3.9) | `HORST_INSTALLER_DRYRUN=1`: gleiches Fenster, gleicher Text, gleicher Knopf — Paket in die Übungs-Wurzel statt `pkexec pacman -U`. Ohne den Schalter hieße ein echter Lauf: Horst wird wirklich installiert. |
| 1b Was installiert **würde** | **ja, ohne jede Änderung** | `bsdtar -xf electron/dist/horst-<VERSION>.pacman -C <übungs-wurzel>` → `/opt/Horst/…`, Desktop-Datei und Icon liegen dann in der Übungs-Wurzel; das echte `/opt/Horst` bleibt unberührt. |
| 2 `after-install.sh` | **nein** (root-Arbeit: `update-alternatives`, AppArmor, `session.slice`) | Inhalt wird gelesen, nicht ausgeführt. |
| 3 Erster Start mit Willkommensdialog | **ja** | die ausgepackte Kopie `<wurzel>/opt/Horst/horsti` starten (oder `npm run dev` in `electron/` — das nutzt `target/release/horst`, `electron/node_modules` ist vorhanden), mit `HOME` und `XDG_DATA_HOME` in die Übungsordner: `is_first_run()` ist wahr, der Dialog erscheint wirklich. |
| 4 Terminalfenster mit allen Fragen | **ja** | Knopf "Automatisch einrichten" in der Übungs-Instanz → Konsole-Fenster mit dem Skript. |
| 5 echtes Bauen und Laden | **nein** (Trockenlauf) | erst nach Freigabe, im echten Lauf. |

**Eine ehrliche Grenze in Stufe 3:** die Server-Sonde ist fest auf `http://127.0.0.1:8080/v1/models`
geschrieben (`src/ipc.rs:376`). Auf einem echten Neugerät findet sie nichts, auf diesem Rechner
findet sie Strata. Der Willkommensdialog erscheint in der Übung wie beim echten Erststart, aber die
Rückmeldung nach "Ja, habe ich" lautet "Server gefunden" statt nach der Server-Adresse zu fragen.
Zwei Wege, das echt nachzubilden: die Sonde auf einen freien Port stellen (kleine Änderung,
**offen, siehe 6.6**) oder Strata für die Dauer der Übung stoppen.

### 4.3 Was umgebogen wird

| Was | Wie | Beleg, dass es wirkt |
|---|---|---|
| Home-Ordner | `HOME=/tmp/horst-installer-uebung/home` | Log, `~/bin`, Modellordner, Desktop-Merker landen dort |
| Horst-Datenordner | `XDG_DATA_HOME=$HOME/.local/share` | `src/config.rs:9-15` liest `XDG_DATA_HOME` zuerst |
| "erster Start" erzeugen | leerer Datenordner: kein `config.json`, kein `.welcome_shown` | `src/config.rs:129` |
| Gesprächs-Workspace | `HORST_WORKSPACE=/tmp/horst-installer-uebung/workspace` | isolierte Historie, echte Historie unberührt |
| nichts ausführen | `HORSTI_LLMSETUP_DRYRUN=1` | `run()` (Zeile 40-46) druckt `[Trockenlauf]` |
| **Fragen trotzdem stellen** (neu) | `HORSTI_LLMSETUP_ASK=1` | nötig, weil der Trockenlauf an jeder Auswahlstelle zuerst kommt und die Dialoge überspringt (Zeile 103, 190, 277, 356) |
| Zielordner | `HORSTI_LLMSETUP_INSTALL_DIR`, `_MODEL_DIR` | Abschnitte 2, 5, 6 schreiben nur dorthin |
| Hardware gezielt | `HORSTI_LLMSETUP_TEST=cuda\|vulkan\|cpu`, `_VRAM_MB` | Abschnitt 1 (Zeile 78, 160-176) |
| **Antworten steuern** (neu) | `HORSTI_LLMSETUP_VISION=j\|n` und `HORSTI_LLMSETUP_FLUX=j\|n` | nötig, weil der Trockenlauf Fragen überspringt (Zeile 356) und Antworten nicht eingegeben werden können |
| WebSocket-Port | `HORST_WS_PORT=<freier Port>` | `src/main.rs:114` — die laufende installierte Instanz und die Übungs-Instanz laufen nebeneinander, nicht auf einem Port |
| Electron-Profil | folgt automatisch aus `HORST_WORKSPACE` | `electron/main.js:12-13` setzt `userData` pro Workspace-Hash → eigener Workspace heißt eigenes Electron-Profil, der GPU-Cache/Lock der laufenden Instanz bleibt frei |

### 4.4 Prüfschritte — einer nach dem anderen, **jeder sichtbar**

| # | Schritt | Was zu sehen ist |
|---|---|---|
| 1 | Übungsordner anlegen: `mkdir -p /tmp/horst-installer-uebung/{wurzel,home,server,modelle,workspace}` | vier leere Ordner; `/home/hubi/.local/share/horsti` und `/opt/Horst` unverändert (md5 von `config.json` und `memory.json` vorher/nachher) |
| 2 | Paketinhalt auspacken: `bsdtar -xf electron/dist/horst-0.1.250.pacman -C …/wurzel` | in der Übungs-Wurzel entsteht genau das, was installiert würde: `opt/Horst/…` mit `resources/horst`, `usr/share/applications/horsti.desktop`, Icon |
| 3 | **Erster Start der Übungs-Instanz** (`<wurzel>/opt/Horst/horsti` mit umgebogenem `HOME`/`XDG_DATA_HOME`, eigenem Workspace, eigenem Port) | **Willkommensdialog erscheint im Horst-Fenster** — derselbe Dialog, den ein neuer Nutzer sieht |
| 4 | Knopf "Automatisch einrichten" klicken | Horst-Fenster meldet den Hinweis, dann **öffnet sich ein Konsole-Fenster** mit dem Einrichtungsskript |
| 5 | Trockenlauf, **jetziger** Stand | Abbruch "unterstützt nur Debian/Ubuntu/Mint" (Zeile 68) — der belegte Ist-Zustand, auf CachyOS |
| 6 | pacman-Zweig gebaut (3.1), Schritt 5 wiederholen | `[Trockenlauf] sudo pacman -S …` |
| 7 | FLUX-Frage gebaut (3.2), vier Fälle durchspielen: `FLUX=j`, `FLUX=n`, `TEST=cpu` (Frage darf nicht erscheinen), Ausweich-Weg "Server außerhalb" (Frage darf nicht erscheinen) | Frage erscheint auf dem llama.cpp-Pfad nach der Vision-Frage, Größenangabe stimmt mit 3.4, Abschnitt 9 zeigt die Entscheidung |
| 8 | Engine- und Modell-Abschnitte gebaut (3.3, 3.4) | `[Trockenlauf] cmake … -DSD_CUDA=ON` bzw. `-DSD_VULKAN=ON`; jede Modell-URL einzeln mit `curl -fsI` erreichbar |
| 9 | Umschalter-Generierung (3.5) und Merker (3.7) | die erzeugte Datei im Übungs-Datenordner ansehen: `sd-cli`-Pfad, Server-Stop/-Start, Ausgabedordner |
| 10 | **erst nach Freigabe:** echter Lauf, der Engine und Modelle wirklich baut | Bau, Download, echtes Testbild |

### 4.5 Was bewusst nicht simuliert wird

Die root-Stufe wird nicht ausgeführt: `pkexec`-Passwort, `pkexec pacman -U` und `after-install.sh`
(`update-alternatives`, `chrome-sandbox`-Rechte, AppArmor-Profil, `session.slice`-Gewichte) bleiben
ungeöffnet. Was installiert **würde**, ist in Prüfschritt 2 als ausgepackte Übungs-Wurzel sichtbar —
dieselben Dateien, nur nicht im System.

### 4.6 Zuschauen statt Kopflos-Ablauf

Die Übung ist dazu da, dass der Nutzer sieht, was die Erinstallierung tut und wie sie reagiert. Kein
Lauf läuft versteckt im Hintergrund — und **nichts, was in der Übung läuft, ist die installierte
Horst-Instanz.** In dem Zustand, um den es geht, existiert sie noch nicht.

**Wer welches Fenster öffnet:**

| Fenster | Wer es öffnet | Beleg |
|---|---|---|
| Horst-Fenster mit Willkommensdialog | die **Übungs-Instanz** selbst (ausgepackte Paketkopie oder Dev-UI) | `src/ipc.rs:365-383`, `electron/renderer/app.js:116-185` |
| Konsole-Fenster mit dem Einrichtungsskript | die Übungs-Instanz über `terminal_launch::run_script_in_terminal()` | `src/llm_server_setup.rs:31-34`, `src/terminal_launch.rs:12` |
| Zenity-Auswahlfenster (Grafikkarte, Ordner, Modell) | das Einrichtungsskript | Zeile 105-113, 189-196, 279-288 |

Von der Versuchskette `ptyxis`, `gnome-terminal`, `mate-terminal`, `xfce4-terminal`, `konsole`,
`x-terminal-emulator` ist auf **diesem** Rechner nur `konsole` vorhanden (geprüft: die anderen fünf
fehlen) — es erscheint also ein echtes Konsole-Fenster auf dem Schreibtisch.

Darin läuft genau das, was ein neuer Nutzer sieht:

| Auswahlstelle | Was der Nutzer sieht | Beleg |
|---|---|---|
| Grafikkarte (mehrere) | **Zenity-Dialog** mit Radiolist | Zeile 105-113, `zenity` ist installiert |
| Zielordner, Modellordner | **Zenity-Ordnerwahl** | `pick_folder()` Zeile 189-196 |
| Modellstufe | **Zenity-Radioliste** mit allen Stufen | Zeile 279-288 |
| Vision-Frage 3a | **Text + `read` im Konsole-Fenster** | Zeile 358-371 — diese Frage hat als einzige keinen Zenity-Zweig |
| neue FLUX-Frage 3b | wie 3a: Text + `read` im Fenster | 3.2 |

Damit das im Trockenlauf wirklich so abläuft, braucht das Skript den Schalter
`HORSTI_LLMSETUP_ASK=1`: heute steht die Trockenlauf-Prüfung an jeder Auswahlstelle **zuerst**
und überspringt Dialog und `read` vollständig. Mit dem Schalter gilt:

```
if Trockenlauf und kein ASK  → erzwungene Standardantwort (bisheriges Verhalten, bleibt)
if ASK                       → Dialog bzw. Terminal-read, der Nutzer antwortet selbst
                               alles danach bleibt Trockenlauf (nichts wird ausgeführt)
```

Der Nutzer antwortet also selbst — die Antwort-Schalter aus 4.1 bleiben als Notnagel für
läufe ohne Fenster erhalten.

**Zuschauen und Nachlesen zugleich.** Jeder Lauf wird zusätzlich mit `tee` nach
`/tmp/horst-installer-uebung/mitlauf.log` geschrieben. Das Fenster ist für den Nutzer da, die
Datei ist das, was danach verglichen wird (welche Zeile, welcher `[Trockenlauf]`-Befehl, welche
Antwort). Nichts, was im Fenster steht, ist danach weg.

**Ankündigung vorher.** Der Schreibtisch wird benutzt, hier wird gearbeitet. Vor jedem Lauf,
der ein Fenster öffnet, wird angesagt: welches Fenster erscheint, welcher Ordner als Zuhause
dient, und dass nichts ausgeführt wird. Der echte Horst (PID 379220) läuft dabei unberührt
weiter — die Übung nutzt eigenen Datenordner, eigenen Workspace, eigenen WebSocket-Port.

## 5. Reihenfolge der Arbeit (Vorschlag)

| # | Arbeit | Prüf-Befehl |
|---|---|---|
| 0 | **Übungsumgebung aufbauen** (4.3, Prüfschritte 1-4) | Paket in die Übungs-Wurzel auspacken, Übungs-Instanz starten, Willkommensdialog und Konsole-Fenster sehen |
| 1 | pacman-Zweig (3.1) | Prüfschritt 5 und 6 |
| 2 | Frage 3b (3.2) + ASK- und Antwort-Schalter | Prüfschritt 7, vier Fälle |
| 3 | Engine-Abschnitt 5b (3.3) | Prüfschritt 8, Backend variiert |
| 4 | Modell-Abschnitt 6b (3.4) | `curl -fsI` pro URL, Prüfschritt 8 |
| 5 | Testbild-Abschnitt 6c (3.6) | Trockenlauf; echter Test erst nach Freigabe |
| 6 | Umschalter-Generierung (3.5) + Merker (3.7) | Prüfschritt 9, erzeugte Dateien ansehen |
| 7 | Skill-Text (3.8) | Text gegen den neuen Ablauf lesen |
| 8 | Version 0.1.251 → 0.1.252 (Cargo.toml, Cargo.lock, electron/package.json) | `cargo check --jobs 7` |

Task 0 steht bewusst vorn: ohne die Übung gibt es keinen Ort, an dem die Tasks 1-6 sichtbar
durchgespielt werden können. Er ändert kein Produktcode-Teil, er richtet nur die Ordner und die
Übungs-Instanz ein.

Keine Unit-Tests (Projektverabredung), `cargo check` statt Release-Bau, Version pro Task,
kein Commit ohne ausdrücklichen Auftrag.

## 6. Offen — braucht deine Entscheidung

1. **Welche Modellfassung wird ausgeliefert** (3.4): voll 24,6 GB (läuft hier) oder klein
   9,7 GB (muss erst am Bild geprüft werden) oder dem Nutzer beim Setup abgefragt.
2. **Umschalter-Konflikt** (2.3, 3.5): wie verhindert Horst, dass eine maschinenspezifische
   Fassung beim nächsten Start überschrieben wird.
3. **Gehört die Umschalter-Generierung in diesen Task** oder danach (sie ist der größte Punkt).
4. **Vorher committet?** `Cargo.toml` und `electron/package.json` stehen im Arbeitsbaum auf
   0.1.251, der letzte Commit ist 0.1.250 — die Umschalter-/Skill-Arbeit von heute ist noch
   unversioniert. 0.1.252 würde darauf gebaut.
5. **Installer-Fenster sichtbar machen** (4.2, Stufe 1): soll der Qt-Installer einen
   Trockenlauf-Schalter bekommen, damit sein Fenster in der Übung gefahrlos zu sehen ist? Ohne
   ihn ist diese Stufe nur als ausgepackter Inhalt sichtbar, nicht als Ablauf.
6. **Server-Sonde in der Übung** (4.2): die Sonde ist fest auf `127.0.0.1:8080` geschrieben und
   findet hier Strata. Sonde für die Übung auf freien Port stellen, Strata stoppen, oder die
   Abweichung hinnehmen?

## 7. Als meine Entscheidungen markiert (beim Prüfen belegt, nicht von dir gesagt)

- Frageort als eigener Abschnitt 3b, nicht im Vision-`if`; Standardantwort N.
- FLUX-Frage als Zenity-Dialog wie die Modellwahl, Terminal-`read` nur als Fallback. Die
  Vision-Frage 3a bleibt dabei unangetastet (sie hat keinen Zenity-Zweig) — Angleichung wäre ein
  eigener Auftrag.
- Trockenlauf braucht den Schalter `HORSTI_LLMSETUP_ASK=1`, sonst stellt das Skript gar keine
  Fragen und es ist nichts zu sehen (4.3, 4.6).
- FLUX nur auf dem llama.cpp-Pfad und nur mit erkannter GPU; ohne GPU wird nur informiert.
- Modell-URLen: `unsloth` (Diffusion) und `Comfy-Org` (Textencoder, VAE); die Doku-Vorschläge
  `leejet` (404) und `black-forest-labs` (401, Lizenzschranke) fallen raus.
- Modelle in einen Unterordner, damit das Sprachmodell-Menü sie nicht anfasst.
- Engine-Klon mit Unterpunkten, Pull inklusive `submodule update`.
- Testbild **vor** dem Serverstart (Reihenfolge 5b → 6b → Testbild → 7 → 8).
- Der generierte Umschalter ruft `sd-cli` selbst auf; eine private Startdatei wird nicht erzeugt.
- Merkerdatei `flux_eingerichtet.json` im Datenordner als einzige verlässliche Information.
- Trockenlauf braucht Antwort-Schalter; ohne sie ist Prüfschritt 7 nicht ausführbar.
- Skill-Text wird weiterhin nie über Vorhandenes geschrieben; verlässlich ist der Merker.
- Die Server-Sonde bleibt für die Übung, wie sie ist (fest auf `127.0.0.1:8080`): kein
  Produktcode wird für Testzwecke verbogen, und Strata wird nicht gestoppt. Die Abweichung
  ("Server gefunden" statt Neugeräte-Fall) wird beim Zuschauen ausdrücklich gesagt.
- Die Übung beginnt mit dem Nachbau der Erinstallierungs-Kette (4.1), nicht mit einer Änderung am
  Einrichtungsskript. Nichts in der Übung ist die installierte Horst-Instanz — in diesem Zustand
  gibt es sie noch nicht.
