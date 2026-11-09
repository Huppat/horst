#!/usr/bin/env bash
# flux-umschalter.sh — Text-Server anhalten, FLUX Bilder erzeugen lassen, Text-Server wieder starten.
#
# Benutzung (Optionsnamen wie bei sd-cli, Prompt kommt zuerst):
#   ./flux-umschalter.sh "PROMPT" [-b N] [--steps N] [-W N] [-H N] [-o NAME] [-i BILD] [--strength N]
#     -b, --batch-count N   Anzahl Bilder in EINEM Lauf   (Standard 1)
#         --steps N         Rechenschritte pro Bild  (Standard: Fassung dieser Maschine)
#     -W, --width / -H      Bildmaß in Pixeln             (Standard 1024 x 1024)
#     -o, --output NAME     Dateiname ohne Pfad           (Standard flux-<hhmmss>.png)
#     -i, --init-img BILD   Vorlagenbild (Pfad)           (Standard: keine Vorlage)
#         --strength N      Wie stark die Vorlage verändert wird, 0.0 bis 1.0 (Standard 0.75)
#   Details: ./flux-umschalter.sh --help
#
# Mehrere Prompts in EINEM Umschalt-Vorgang — der Text-Server hält dabei nur EIN Mal an
# und kommt nur EIN Mal zurück, gleich ob ein Bild oder sechs gerechnet werden:
#   ./flux-umschalter.sh --prompt-file suedsee-draufsicht.txt --prompt-file suedsee-seitlich.txt [--steps N] [-W N] [-H N]
#     --prompt-file DATEI   eine Datei mit GENAU EINEM Prompt. Die Option darf wiederholt
#                           werden; pro Datei gibt es EINEN sd-cli-Durchgang. Der Ausgabename
#                           kommt aus dem Dateinamen: suedsee-draufsicht.txt -> suedsee-draufsicht.png
#     Achtung: HIER ist die Option wiederholbar. sd-cli selbst nimmt mit seinem eigenen
#     --prompt-file genau eine Datei und genau einen Prompt — die Dateien liest dieses Skript.
#
# Es wird nichts gelöscht und nichts überschrieben: ein Bild, das einmal erzeugt ist, bleibt
# stehen. Ist ein Name schon vergeben, wird durchgezählt (basis-2.png) und das gesagt.
#
# Bewusst KEIN "set -e": Strata soll in jedem Fall wieder laufen, auch wenn FLUX
# zwischendurch fehlschlägt. Ein kaputtes Bild ist verkraftbar, ein toter Server nicht.
#
# Auslieferung: Diese Datei ist die VORLAGE. Horst legt sie beim Start als
# flux-umschalter-vorlage.sh in seinen Datenordner (~/.local/share/horsti/). Die
# Einrichtungsroutine (src/horsti_einrichtung.sh, umschalter_schreiben()) füllt den
# Maschinenblock unten auf die Pfade, die sie gerade eingerichtet hat, und schreibt das
# Ergebnis als flux-umschalter.sh — von dem aus sie benutzt wird. Horst schreibt die
# fertige Datei nur, wenn sie fehlt: was der Nutzer selbst geändert hat, bleibt stehen.
# Die Meisterdatei liegt im Repo bei src/flux_umschalter.rs.
#
# FLUX wird hier selbst gerechnet (direkter sd-cli-Aufruf): auf einem frisch eingerichteten
# Rechner gibt es keine private Startdatei, und eine private Startdatei gehört nicht zum
# Programm.

set -uo pipefail

# --- Pfade dieser Maschine --------------------------------------------------------
# Die Einrichtungsroutine setzt diese Zeilen beim Einrichten. Ungefüllt heißt: auf diesem
# Rechner ist die Bild-Erzeugung nicht eingerichtet — der Umschalter sagt das und rechnet
# nichts, statt ins Leere zu laufen.
MASCHINE_ENGINE=""          # llama | strata
MASCHINE_SERVER=""          # der Text-Server: /usr/bin/llama-server bzw. ~/.local/bin/strata
MASCHINE_PORT=8080          # bleibt 8080 (Horsts Sonde steht darauf)
MASCHINE_MODELLORDNER=""    # der Ordner, in dem die FLUX-Ordner liegen
MASCHINE_SD_CLI=""          # das sd-cli dieses Rechners — gebaut oder gefunden
MASCHINE_FLUX_ORDNER=""     # der FLUX-Ordner dieser Fassung (flux-2-klein-9b/ oder flux-3-image-klein/)
MASCHINE_FLUX_DIFFUSION=""  # die Diffusionsdatei, wie sie auf diesem Rechner liegt
MASCHINE_FLUX_ENCODER=""    # der Textencoder, wie er auf diesem Rechner liegt
MASCHINE_FLUX_MMPROJ=""     # das Vision-Stück zum Textencoder (leer: keins — FLUX.2 hat keines)
MASCHINE_FLUX_VAE=""        # die VAE (beide Fassungen benutzen dieselbe VAE)
MASCHINE_FLUX_SCHRITTE=12   # Standardschritte dieser Fassung: FLUX.2 12, FLUX.3 destilliert 16
MASCHINE_FLUX_MASSVIELE=8   # Bildmaße nur als Vielfache davon: FLUX.2 8, FLUX.3 16
MASCHINE_STARTBEFEHL=""     # der Befehl des Servers, der beim Einrichten auf dem Port bediente

# Bild-Ausgabe ist immer dieser Ordner — nie der Modellordner.
FLUX_DIR="$HOME/Bilder/KI/flux"

# Die FLUX-Modelle liegen im Unterordner flux-2-klein-9b/ (FLUX.3: flux-3-image-klein/),
# nicht flach im Modellordner: flach abgelegt würde die Einrichtungsroutine beim nächsten
# Lauf ein Bildmodell als Sprachmodell anbieten (sie sammelt *.gguf nur in der obersten
# Ordnerstufe). Innerhalb dieses Ordners liegt die Diffusion flach.
# Welche Dateien es genau sind, sagt die Einrichtung — ein Rechner mit anderer
# Quantisierung oder mit einer VAE aus dem FLUX.2-Ordner hat andere Namen, als sie sich
# hier erraten ließen. Darum kommen die fertigen Pfade in den Maschinenblock.
FLUX_MODELL_ORDNER="$MASCHINE_FLUX_ORDNER"
FLUX_DIFFUSION="$MASCHINE_FLUX_DIFFUSION"
FLUX_ENCODER_DATEI="$MASCHINE_FLUX_ENCODER"
FLUX_MMPROJ_DATEI="$MASCHINE_FLUX_MMPROJ"
FLUX_VAE="$MASCHINE_FLUX_VAE"

RUN_DIR="/tmp/flux-umschalter"
STAMP="$(date +%Y%m%d-%H%M%S)"
LOG="$RUN_DIR/run-$STAMP.log"
FLUXLOG="$RUN_DIR/flux-$STAMP.log"
STRATALOG="$RUN_DIR/strata-$STAMP.log"
STATUS="$RUN_DIR/status.txt"

# --- Argumente --------------------------------------------------------------------
# Die Optionsnamen sind dieselben wie bei sd-cli, es gibt keine eigenen Namen dafür.
# Der Prompt ist das einzige freie Argument und kommt immer zuerst.
ANZAHL=1
STEPS=${MASCHINE_FLUX_SCHRITTE:-12}   # die Fassung dieser Maschine entscheidet
WIDTH=1024
HEIGHT=1024
IMG_NAME=""
IMG_PATH=""           # wird pro Durchgang gesetzt (name_vergeben); leer, bis einer läuft
IMG_NAME_GESETZT=0    # -o/--output wurde genannt (mit --prompt-file ist das nicht erlaubt)
PROMPT=""
PROMPT_DATEIEN=()     # --prompt-file, so oft genannt — pro Datei EIN Durchgang
INIT_IMG=""
STRENGTH=""
VORLAGEN_MASS=""

usage() {
  cat <<'EOF'
Benutzung:
  flux-umschalter.sh "PROMPT" [Optionen]

  -b, --batch-count N   Anzahl Bilder in EINEM Lauf (Standard: 1)
      --steps N         Rechenschritte pro Bild (Standard: die Fassung dieser Maschine —
                        12 bei FLUX.2 klein, 16 bei FLUX.3 Image Klein)
  -W, --width N         Bildbreite in Pixeln (Standard: 1024)
  -H, --height N        Bildhöhe in Pixeln (Standard: 1024)
  -o, --output NAME     Dateiname ohne Pfad, ohne .png (Standard: flux-<hhmmss>.png)
  -i, --init-img BILD   Vorlagenbild (Pfad zu einer Bilddatei). Ohne diese Option wird
                        nur aus dem Prompt gerechnet (Text-zu-Bild).
      --strength N      Wie stark das Vorlagenbild umgearbeitet wird: 0.0 = fast
                        unverändert, 1.0 = völlig neu. Standard 0.75, passend ist oft
                        0.45 bis 0.75. Ohne --init-img wird --strength ignoriert.

  --prompt-file DATEI   Datei mit GENAU EINEM Prompt. Darf wiederholt werden: eine Datei
                        pro Bild-Idee. Pro Datei wird EIN sd-cli-Durchgang gerechnet, der
                        Text-Server hält für alle Durchgänge zusammen nur EIN Mal an. Der
                        Ausgabename kommt aus dem Dateinamen (suedsee-draufsicht.txt wird
                        zu suedsee-draufsicht.png), deshalb ist --output mit --prompt-file
                        nicht erlaubt. Ein freier Prompt und --prompt-file zusammen sind
                        ebenfalls nicht erlaubt.

Ausgabe immer nach ~/Bilder/KI/flux. Kein '%' im Prompt und kein '%' im Dateinamen.
Es wird nichts gelöscht und nichts überschrieben: ist der Name schon da, wird durchgezählt
(basis-2.png) und das gemeldet.
EOF
}

while [ $# -gt 0 ]; do
  # Jeder Optionsname hier braucht einen Wert. Fehlt er, ist das Argument-Ende erreicht:
  # bash lehnt "shift 2" bei nur einem Restargument ab und verändert $# nicht, die
  # Schleife würde endlos am selben Optionsnamen drehen. Darum vorher abbrechen.
  case "$1" in
    -b|--batch-count|--steps|-W|--width|-H|--height|-o|--output|-i|--init-img|--strength|--prompt-file)
      [ "$#" -ge 2 ] || { echo "Option $1 braucht einen Wert." >&2; usage >&2; exit 1; } ;;
  esac
  case "$1" in
    -b|--batch-count) ANZAHL="${2:-}";   shift 2 ;;
    --steps)          STEPS="${2:-}";    shift 2 ;;
    -W|--width)       WIDTH="${2:-}";    shift 2 ;;
    -H|--height)      HEIGHT="${2:-}";   shift 2 ;;
    -o|--output)      IMG_NAME="${2:-}"; IMG_NAME_GESETZT=1; shift 2 ;;
    -i|--init-img)    INIT_IMG="${2:-}"; shift 2 ;;
    --strength)       STRENGTH="${2:-}"; shift 2 ;;
    --prompt-file)    PROMPT_DATEIEN+=("${2:-}"); shift 2 ;;
    -h|--help)        usage; exit 0 ;;
    -*)               echo "unbekannte Option: $1" >&2; usage >&2; exit 1 ;;
    *)                if [ -z "$PROMPT" ]; then PROMPT="$1"; shift
                      else echo "zweite freie Angabe ohne Optionsnamen: $1" >&2; exit 1; fi ;;
  esac
done

# --- Prompte ----------------------------------------------------------------------
# Ein freier Prompt wie immer, oder mehrere Prompt-Dateien (--prompt-file wiederholt).
# Beides zusammen geht nicht: dann steht nicht fest, was gerechnet werden soll.
if [ "${#PROMPT_DATEIEN[@]}" -gt 0 ]; then
  if [ -n "$PROMPT" ]; then
    echo "Prompt und --prompt-file zusammen — entscheid dich für eines von beiden." >&2; exit 1
  fi
  if [ "$IMG_NAME_GESETZT" = 1 ]; then
    echo "-o/--output ist mit --prompt-file nicht erlaubt: der Name kommt aus dem Dateinamen der Prompt-Datei." >&2; exit 1
  fi
elif [ -z "$PROMPT" ]; then
  usage >&2; exit 1
fi

for z in ANZAHL STEPS WIDTH HEIGHT; do
  case "${!z}" in ''|*[!0-9]*) echo "$z ist keine Zahl: '${!z}'" >&2; exit 1 ;; esac
done
[ "$ANZAHL" -lt 1 ] && ANZAHL=1
[ "$ANZAHL" -gt 6 ] && { echo "--batch-count über 6 wird nicht unterstützt." >&2; exit 1; }

# Die Durchgänge, fertig gelesen, BEVOR der Text-Server gestoppt wird: eine fehlende oder
# leere Prompt-Datei darf den Server nicht grundlos für eine halbe Minute abschalten.
# PROMPT_TEXT ist, was sd-cli bekommt; BASISNAME ist der Ausgabename ohne Endung. Bei
# Prompt-Dateien kommt der Name aus dem Dateinamen — suedsee-draufsicht.txt wird zu
# suedsee-draufsicht.png.
PROMPT_TEXT=()
BASISNAME=()
if [ "${#PROMPT_DATEIEN[@]}" -gt 0 ]; then
  for datei in "${PROMPT_DATEIEN[@]}"; do
    [ -f "$datei" ] || { echo "Prompt-Datei nicht gefunden: '$datei'" >&2; exit 1; }
    text="$(cat "$datei" 2>/dev/null)"
    [ -n "$text" ] || { echo "Prompt-Datei ist leer: '$datei'" >&2; exit 1; }
    case "$text" in *%*) echo "Prompt darf kein '%' enthalten (sd-cli deutet %d als Nummer): '$datei'" >&2; exit 1 ;; esac
    bn="$(basename "$datei")"; bn="${bn%.*}"
    case "$bn" in ''|*%*) echo "aus dem Dateinamen lässt sich kein brauchbarer Name bilden: '$datei'" >&2; exit 1 ;; esac
    for schon in "${BASISNAME[@]}"; do
      [ "$schon" = "$bn" ] && { echo "zwei Prompt-Dateien mit demselben Namen: '$datei' — ihre Bilder würden auf dieselbe Datei zielen." >&2; exit 1; }
    done
    PROMPT_TEXT+=("$text")
    BASISNAME+=("$bn")
  done
else
  case "$PROMPT" in *%*) echo "Prompt darf kein '%' enthalten (sd-cli deutet %d als Nummer)." >&2; exit 1 ;; esac
  [ -z "$IMG_NAME" ] && IMG_NAME="flux-$(date +%H%M%S).png"
  case "$IMG_NAME" in *%*) echo "Dateiname darf kein '%' enthalten." >&2; exit 1 ;; esac
  case "$IMG_NAME" in *.png) ;; *) IMG_NAME="$IMG_NAME.png" ;; esac
  PROMPT_TEXT+=("$PROMPT")
  BASISNAME+=("${IMG_NAME%.png}")
fi

# Bildmaße als Vielfache der Fassung: FLUX.2 klein nimmt Vielfache von 8, FLUX.3 Image
# Klein nimmt nur Vielfache von 16 (Rezept flux3-klein im stable-diffusion.cpp-Zweig).
# Eine bestellte 1080 wird auf das nächste Vielfache gerückt — und es wird gesagt, dass
# sie gerückt ist, statt stillschweigend ein anderes Bild zu liefern.
VIEL=${MASCHINE_FLUX_MASSVIELE:-8}
case "$VIEL" in ''|*[!0-9]*) VIEL=8 ;; esac
for z in WIDTH HEIGHT; do
  GERUECKT=$(awk -v w="${!z}" -v v="$VIEL" 'BEGIN{r=int(w/v+0.5)*v; if(r<v)r=v; printf "%d", r}')
  if [ "$GERUECKT" != "${!z}" ]; then
    echo "Hinweis: $z von ${!z} auf $GERUECKT gerückt — diese Fassung nimmt nur Vielfache von $VIEL." >&2
    printf -v "$z" '%s' "$GERUECKT"
  fi
done
BESTELLT_MASS="${WIDTH}x${HEIGHT}"

# --- Vorlage ---------------------------------------------------------------------
if [ -n "$INIT_IMG" ]; then
  if [ ! -f "$INIT_IMG" ]; then
    echo "Vorlagenbild nicht gefunden: '$INIT_IMG'" >&2; exit 1
  fi
  # Kein '%' im Vorlagenpfad (sd-cli-Verhalten wie beim Dateinamen)
  case "$INIT_IMG" in *%*) echo "Vorlagenpfad darf kein '%' enthalten." >&2; exit 1 ;; esac
  # Stärke: Standard 0.75, erlaubt ist 0.0 bis 1.0 (Dezimalzahl mit Punkt)
  [ -z "$STRENGTH" ] && STRENGTH="0.75"
  case "$STRENGTH" in
    ''|*[!0-9.]*) echo "--strength ist keine Zahl: '$STRENGTH'" >&2; exit 1 ;;
  esac
  awk -v s="$STRENGTH" 'BEGIN{ if (s<0 || s>1) exit 1 }' || {
    echo "--strength muss zwischen 0.0 und 1.0 liegen (angegeben: $STRENGTH)" >&2; exit 1; }

  # Die Vorlage gibt das Seitenverhältnis an: die längere Seite der Vorlage bekommt das
  # größere der beiden bestellten Maße, die kürzere Seite skaliert im Verhältnis der Vorlage
  # mit. Grund - sd-cli schneidet bei abweichendem Seitenverhältnis ein Stück aus der Vorlage
  # heraus, bei Querformat links und rechts, bei Hochformat oben und unten. Die ganze Vorlage
  # soll zu sehen bleiben. Gerundet auf ein Vielfache der Fassung ($VIEL), weil sd-cli
  # nur solche Maße annimmt.
  TW="$(identify -format '%w' "$INIT_IMG" 2>/dev/null)"
  TH="$(identify -format '%h' "$INIT_IMG" 2>/dev/null)"
  case "$TW$TH" in ''|*[!0-9]*) echo "Vorlagenmaß nicht lesbar: '$INIT_IMG'" >&2; exit 1 ;; esac
  MAESSE="$(awk -v tw="$TW" -v th="$TH" -v w="$WIDTH" -v h="$HEIGHT" -v viel="$VIEL" 'BEGIN{
    m  = (w > h) ? w : h
    if (tw >= th) { nw = m;                   nh = int(m * th / tw / viel + 0.5) * viel }
    else          { nw = int(m * tw / th / viel + 0.5) * viel; nh = m }
    if (nw < viel) nw = viel
    if (nh < viel) nh = viel
    print nw, nh }')"
  WIDTH="${MAESSE% *}"; HEIGHT="${MAESSE#* }"
  if [ "${WIDTH}x${HEIGHT}" != "$BESTELLT_MASS" ]; then
    echo "Hinweis: Maß an die Vorlage (${TW}x${TH}) angepasst: ${BESTELLT_MASS} -> ${WIDTH}x${HEIGHT}" >&2
    VORLAGEN_MASS="Maß an die Vorlage (${TW}x${TH}) angepasst: ${BESTELLT_MASS} -> ${WIDTH}x${HEIGHT}"
  fi
else
  [ -n "$STRENGTH" ] && echo "Hinweis: --strength ohne -i/--init-img wird ignoriert." >&2
  STRENGTH=""
fi

# Der Ausgabename wird erst pro Durchgang gesetzt (name_vergeben weiter unten): bei mehreren
# Prompt-Dateien bringt jeder Durchgang seinen eigenen Namen aus der Datei mit, und kein Name
# darf ein vorhandenes Bild treffen. IMG_NAME und IMG_PATH sind darum während des Laufes
# wechselnd — sie gehören immer zum Durchgang, der gerade rechnet.

# KEINE Frist nach oben mehr (umgebaut am 7. November 2026). Fertig ist FLUX, wenn die
# eigene Meldung im Log steht; abgestürzt ist es, wenn der Prozess weg ist. Die einzige
# Uhr ist die Stillstandsuhr: sie misst nicht, wie lange ein Lauf dauert, sondern wie lange
# das Log stillsteht, obwohl sd-cli lebt. Ein langsamer Lauf kann darum nie mehr abgewürgt
# werden - ein echter Hänger wird nach STILLSTAND_SEKUNDEN ohne neue Logzeile beendet.
# Die erwartete Dauer unten ist nur noch eine Information für den, der das Skript benutzt.
STILLSTAND_SEKUNDEN=300

# Wie lange der Text-Server nach dem FLUX-Lauf höchstens warten darf, bis er sein Modell
# wieder meldet. Die Grenze ist nicht dafür da, einen schnellen Start abzubrechen, sondern
# damit ein Server, der gar nicht anläuft, das Skript nicht für immer festhält.
SERVER_WARTEN_MAX=180
SERVER_WARTEN_TAKT=2

# Zum Vergleich, wie lange ein Lauf voraussichtlich braucht. Gemessen am 8. November 2026 mit
# FLUX.3 Klein (Diffusion Q6_K + Qwen3VL-4B Q8_0) auf dieser Maschine (RTX 4070 SUPER, 12 GiB):
#   1024x1024:  3 Bilder 16 Steps =  42 s      2048x2048:  3 Bilder 16 Steps = 204 s
# Dieselben drei Bilder mit FLUX.2 klein (12 Steps, Standard seit 9.11.2026): 62 s bzw. 260 s —
# FLUX.3 war also schneller, obwohl es MEHR Schritte machte (16 statt 12): 3,7-3,8 s je Step
# gegen 6,2-6,3 s, weil FLUX.2 7,5 GB Diffusionsmodell über die Karte schiebt statt 4,6 GB.
# Achtung: die Formel unten ist mit den FLUX.3-Zahlen gerechnet und sagt für FLUX.2 zu wenig.
# Grundlast (Modelladen + Textencoder, hier ~7 s) läuft pro Stapel nur EIN Mal, darum skaliert
# nur der Step-Anteil mit Bildanzahl und Pixelzahl - und der skaliert NICHT proportional:
# vierfache Pixelzahl kostet das ~4,9-Fache, nicht das Vierfache: die Aufmerksamkeit im Modell
# wächst mit der Zahl der Bildteile überproportional. Der Hochpunkt 1,25 sitzt aus den beiden
# Messpunkten 1024² und 2048² gewonnen über dem rein rechnerischen Wert (1,13) -
# lieber eine Zahl, die zu hoch ist, als eine, die zu niedrig ist.
PIXFAKTOR="$(awk -v w="$WIDTH" -v h="$HEIGHT" 'BEGIN{m=(w*h)/1048576; if(m<1)m=1; printf "%.3f", m^1.25}')"
ERWARTET="$(awk -v a="$ANZAHL" -v s="$STEPS" -v f="$PIXFAKTOR" 'BEGIN{printf "%d", 7 + a*s*0.8*f}')"

FLUX_OK=0
BERICHT=""
NAMEN=()              # die tatsächlich vergebenen Ausgabnamen, einer pro Durchgang
FLUXLOGS=()           # die FLUX-Protokolle, eines pro Durchgang
FEHLER=""             # die Zeilen der Durchgänge, die nicht fertig wurden

log() { printf '%s  %s\n' "$(date +%H:%M:%S)" "$*" | tee -a "$LOG"; }

# --- Hilfsfunktionen --------------------------------------------------------------

# Die PID des Text-Servers wird jedes Mal neu gesucht, sie ändert sich mit jedem Start.
# Der Comm-Filter ist Absicht: pgrep -f würde auf das eigene Shell-Kommando passen.
server_pid() {
  local p c pid
  case "$MASCHINE_ENGINE" in
    strata)
      # Quellbaum (serve/server.py) und Release-Fassung (engine/strata) sind verschiedene
      # Prozesse — beide kommen in Frage, keiner wird geraten.
      for p in $(pgrep -f "serve/server.py" 2>/dev/null) $(pgrep -f "engine/strata" 2>/dev/null); do
        c="$(cat /proc/"$p"/comm 2>/dev/null)"
        case "$c" in
          python* | strata*) printf '%s\n' "$p"; return 0 ;;
        esac
      done
      return 1 ;;
    llama)
      # llama-server ist ein einzelner Prozess — nach Namen gesucht, nicht nach der
      # Kommandozeile (die enthält den Modellpfad, der auf fremden Rechnern variiert).
      pid=$(pgrep -x llama-server 2>/dev/null | head -1)
      [ -n "$pid" ] && { printf '%s\n' "$pid"; return 0; }
      return 1 ;;
    *) return 1 ;;
  esac
}

# Stratas server.py startet die Engine-Kinder selbst; die halten aber VRAM und RAM,
# also müssen sie mit weg, sonst läuft FLUX gegen eine volle Karte.
server_children() {
  [ "$MASCHINE_ENGINE" = strata ] || return 0
  pgrep -x strata-host 2>/dev/null
  pgrep -x strata-vision 2>/dev/null
  pgrep -x strata 2>/dev/null
}

free_vram_mib() { nvidia-smi --query-gpu=memory.free --format=csv,noheader,nounits 2>/dev/null; }
free_ram_mib() { free -m 2>/dev/null | awk 'NR==2{print $7}'; }

# Wie lange ein Prozess auf SIGINT antworten darf, bevor SIGTERM kommt. Gemessen am 9.11.2026
# in zwei Läufen (00:08 und 12:03): Strata hat beide Male auf SIGINT nicht reagiert und ist
# erst durch SIGTERM aufgehört — die vollen 20 Sekunden waren untätig. 5 Sekunden bleiben für
# den Fall, dass ein Prozess doch höflich geht.
SIGINT_FRIST_SEKUNDEN=5

# Ein Prozess wird immer auf dieselbe Art beendet: erst das höfliche Signal, dann
# SIGTERM, zuletzt SIGKILL. Beide halten die Grafikkarte, bis sie weg sind — wie lange
# „Zeit geben" heißt, steht in SIGINT_FRIST_SEKUNDEN.
beende_pid() {   # $1 = PID, $2 = Name für die Meldungen
  local pid=$1 name=$2 i
  log "$name PID $pid: SIGINT"
  kill -INT "$pid" 2>/dev/null
  for i in $(seq 1 "$SIGINT_FRIST_SEKUNDEN"); do
    sleep 1
    if ! kill -0 "$pid" 2>/dev/null; then
      log "$name nach ${i}s beendet (SIGINT hat genügt)"
      return 0
    fi
  done

  log "nach ${SIGINT_FRIST_SEKUNDEN}s noch am Laufen -> SIGTERM"
  kill -TERM "$pid" 2>/dev/null
  for i in $(seq 1 15); do
    sleep 1
    if ! kill -0 "$pid" 2>/dev/null; then
      log "$name beendet (SIGTERM)"
      return 0
    fi
  done

  log "nach SIGTERM immer noch am Laufen -> SIGKILL"
  kill -KILL "$pid" 2>/dev/null
  sleep 3
  if kill -0 "$pid" 2>/dev/null; then
    log "WARNUNG: PID $pid lebt noch"
  else
    log "$name beendet (SIGKILL)"
  fi
}

# Strata fährt sich selbst herunter — das ist der Befehl, der Modell und Karte freigibt.
# Der Dienst-Weg gehört zu llama.cpp (das Arch-Paket bringt seine Dienst-Datei mit).
server_stop() {
  local pid
  case "$MASCHINE_ENGINE" in
    strata)
      if [ -n "$MASCHINE_SERVER" ] && [ -x "$MASCHINE_SERVER" ]; then
        log "Strata herunterfahren: $MASCHINE_SERVER launch --stop"
        "$MASCHINE_SERVER" launch --stop 2>&1 | tee -a "$LOG"
      fi ;;
    llama)
      if llama_unit_da; then
        log "llama-server anhalten: systemctl --user stop llama-server.service"
        systemctl --user stop llama-server.service 2>&1 | tee -a "$LOG"
      fi ;;
    *)
      log "kein Text-Server eingerichtet - es wird nichts beendet"
      return 0 ;;
  esac

  pid="$(server_pid)"
  if [ -z "$pid" ]; then
    log "kein Text-Server-Prozess gefunden - nichts zu beenden"
    return 0
  fi
  beende_pid "$pid" "$MASCHINE_ENGINE"
}

cleanup_children() {
  local p left=""
  for p in $(server_children); do
    kill -TERM "$p" 2>/dev/null && log "Engine-Rest $p beendet"
  done
  sleep 2
  for p in $(server_children); do
    kill -KILL "$p" 2>/dev/null && log "Engine-Rest $p gezwungen beendet"
    left="$left $p"
  done
  [ -n "$left" ] && log "Reste nach SIGKILL:$left"
}

# Die Dienst-Datei des Pakets llama-cpp (Benutzerdienst) — nur wenn es sie gibt, wird
# systemctl überhaupt bemüht.
llama_unit_da() {
  [ -f /usr/lib/systemd/user/llama-server.service ] || [ -f "$HOME/.config/systemd/user/llama-server.service" ]
}

wait_for_gpu() {
  local need=6000 i f=""
  for i in $(seq 1 30); do
    f="$(free_vram_mib)"
    if [ -n "$f" ] && [ "$f" -ge "$need" ]; then
      log "GPU wieder frei: ${f} MiB (nach $((i * 2))s)"
      return 0
    fi
    sleep 2
  done
  log "WARNUNG: GPU nach 60s nur ${f:-?} MiB frei - FLUX startet trotzdem"
  return 1
}

# sd-cli muss wirklich weg sein, bevor der nächste Durchgang startet oder der Text-Server
# zurückkommt: zwei sd-cli gleichzeitig wären zwei Modelle an derselbe Karte, und das ist
# genau der Fall, der den Rechner zulaufen lässt. Fertigmeldung heißt hier nicht beendet -
# sd-cli schreibt nach seiner Meldung erst noch die Dateien.
sd_cli_beenden() {
  local i p
  for i in $(seq 1 30); do
    pgrep -x sd-cli >/dev/null 2>&1 || return 0
    [ "$i" = 1 ] && log "sd-cli arbeitet noch — gewartet, bevor es weitergeht"
    if [ "$i" = 15 ]; then
      for p in $(pgrep -x sd-cli 2>/dev/null); do
        log "sd-cli PID $p wird beendet"
        kill -TERM "$p" 2>/dev/null
      done
    fi
    sleep 2
  done
  for p in $(pgrep -x sd-cli 2>/dev/null); do
    log "sd-cli PID $p wird gezwungen beendet"
    kill -KILL "$p" 2>/dev/null
  done
  sleep 2
  if pgrep -x sd-cli >/dev/null 2>&1; then log "WARNUNG: sd-cli ist immer noch da"; return 1; fi
  return 0
}

# Ein Name pro Durchgang, und es wird nichts gelöscht: ist der Name schon vergeben, wird
# durchgezählt (basis-2.png) statt das vorhandene Bild zu überschreiben. Geprüft werden
# die Namen, die sd-cli wirklich schreibt — bei mehr als einem Bild sind das
# basis_0.png … basis_<N-1>.png, weil sd-cli die Endung abnimmt und anhängt.
name_vergeben() {
  local basis=$1 anhang="" k=1 name belegt p probe
  while :; do
    name="$basis$anhang"
    probe=("$name.png")
    if [ "$ANZAHL" -gt 1 ]; then
      local j
      for j in $(seq 0 $((ANZAHL - 1))); do probe+=("${name}_$j.png"); done
    fi
    belegt=0
    for p in "${probe[@]}"; do [ -e "$FLUX_DIR/$p" ] && belegt=1; done
    if [ "$belegt" = 0 ]; then
      IMG_NAME="$name.png"
      IMG_PATH="$FLUX_DIR/$name.png"
      return 0
    fi
    k=$((k + 1)); anhang="-$k"
    if [ "$k" -gt 50 ]; then
      log "kein freier Name für '$basis' in $FLUX_DIR gefunden"
      return 1
    fi
    log "Name '$name' ist in $FLUX_DIR schon vergeben — nichts wird überschrieben, nichts gelöscht, es heißt jetzt '$basis$anhang'"
  done
}

run_flux() {
  local fluxpid saved gemeldet groesse stillstand=0 verstrichen=0 letzte_groesse=-1 p
  mkdir -p "$FLUX_DIR"
  # Kein rm hier, und keins anderswo: ein Bild, das einmal erzeugt ist, bleibt stehen.
  # Die Fertigerkennung braucht den Namens-Vergleich mit Altbeständen auch nicht mehr —
  # sie kennt die genau erwarteten Dateinamen dieses Durchgangs (report_images), und
  # name_vergeben hat vorher sichergestellt, dass keiner davon schon belegt ist.
  log "FLUX-Start: ${WIDTH}x${HEIGHT}, ${STEPS} Steps, ${ANZAHL} Bild(er), erwartete Dauer ~${ERWARTET}s, Basisname: $IMG_PATH"
  log "Fertig gilt erst mit der Meldung \"${ANZAHL}/${ANZAHL} images saved\" im FLUX-Log. Nach oben keine Frist, nur die Stillstandsuhr: ${STILLSTAND_SEKUNDEN}s ohne jede neue Logzeile."

  # sd-cli wird hier selbst aufgerufen — mit dem Flagsatz, der auf diesem Rechner geprüft
  # ist. Die Bildanzahl geht als --batch-count direkt hin, die Vorlage als --init-img.
  local befehl=("$MASCHINE_SD_CLI"
    --diffusion-model "$FLUX_DIFFUSION"
    --vae "$FLUX_VAE" --vae-format flux2 --vae-tiling
    --llm "$FLUX_ENCODER_DATEI"
    --offload-to-cpu --max-vram -1
    -H "$HEIGHT" -W "$WIDTH"
    --cfg-scale 1.0 --steps "$STEPS" --seed -1
    --batch-count "$ANZAHL" --sampling-method euler
    --flash-attn off,diffusion=on
    -p "$PROMPT" -o "$IMG_PATH")
  # FLUX.3 bringt sein Vision-Stück als eigene Datei (mmproj) — sd-cli will sie als
  # --llm_vision. FLUX.2 hat keins: dann bleibt der Aufruf genau so, wie er geprüft ist.
  [ -n "$FLUX_MMPROJ_DATEI" ] && befehl+=(--llm_vision "$FLUX_MMPROJ_DATEI")
  if [ -n "$INIT_IMG" ]; then
    log "Vorlage: $INIT_IMG (Stärke $STRENGTH)"
    befehl+=(--init-img "$INIT_IMG" --strength "$STRENGTH")
  fi
  log "sd-cli-Aufruf: ${befehl[*]}"
  "${befehl[@]}" > "$FLUXLOG" 2>&1 &
  fluxpid=$!

  while :; do
    sleep 2
    verstrichen=$((verstrichen + 2))

    # 1) Fertig ist, was sd-cli selbst meldet. Bei Stapelbetrieb werden alle Latente
    #    erst fertig gerechnet, dann entschlüsselt, dann am Stück geschrieben - auf eine
    #    einzelne Datei zu schauen wäre hier falsch. Die Zeile nennt auch einen
    #    Teilerfolg wie "2/3".
    gemeldet="$(grep -o '[0-9]*/[0-9]* images saved' "$FLUXLOG" 2>/dev/null | tail -1)"
    if [ -n "$gemeldet" ]; then
      saved="${gemeldet%%/*}"
      log "FLUX meldet \"$gemeldet\" nach ${verstrichen}s"
      if [ "$saved" -ge "$ANZAHL" ]; then
        FLUX_OK=1
        return 0
      fi
      log "nur $saved von $ANZAHL bestellten Bildern geschrieben"
      FLUX_OK=0
      return 1
    fi

    # 2) Der Launcher ist weg, ohne Fertigmeldung: sd-cli ist abgestürzt, denn der
    #    Launcher lässt sd-cli im Vordergrund laufen und exitet erst nach ihm. Sofort
    #    melden — auf eine Logveränderung zu warten, die nie kommt, kostet nur Zeit auf
    #    einem Server, der in der Zeit nicht antworten kann.
    if ! kill -0 "$fluxpid" 2>/dev/null; then
      log "FLUX-Prozess endete nach ${verstrichen}s ohne Fertigmeldung"
      log "FLUX-Ausgabe (letzte 15 Zeilen):"
      tail -15 "$FLUXLOG" 2>/dev/null | tee -a "$LOG"
      FLUX_OK=0
      return 1
    fi

    # 3) Stillstandsuhr: lebt der Prozess, aber das Log schreibt nicht mehr? Gemessen
    #    wird die Größe der Logdatei, nicht die Laufzeit. sd-cli meldet bei 2048x2048
    #    alle ~6s eine Fortschrittszeile, Entschlüsseln eines Bildes dauert ~19s, der
    #    Textencoder ~10s — 300s Stille sind weit über allem, was ein normaler Lauf braucht.
    groesse="$(wc -c < "$FLUXLOG" 2>/dev/null)"
    groesse="${groesse:-0}"
    if [ "$groesse" != "$letzte_groesse" ]; then
      letzte_groesse="$groesse"
      stillstand=0
      continue
    fi
    stillstand=$((stillstand + 2))
    if [ "$stillstand" -ge "$STILLSTAND_SEKUNDEN" ]; then
      log "FLUX: ${STILLSTAND_SEKUNDEN}s lang keine neue Logzeile bei laufendem Prozess - gilt als aufgehalten (${verstrichen}s insgesamt)"
      log "letzte FLUX-Zeile: $(tail -1 "$FLUXLOG" 2>/dev/null)"
      # Hier darf beendet werden, weil ein Stillstand kein laufendes Bild vernichtet.
      # sd-cli wird beim Namen gesucht: nur den Launcher zu killen reicht nicht, sd-cli
      # bliebe als Waise an der GPU hängen und brächte den Strata-Neustart zu Fall —
      # genau das ist in der Nacht zum 7.11.2026 passiert.
      for p in $(pgrep -x sd-cli 2>/dev/null); do
        log "sd-cli PID $p wird beendet"
        kill -TERM "$p" 2>/dev/null
      done
      kill -TERM "$fluxpid" 2>/dev/null
      sleep 5
      for p in $(pgrep -x sd-cli 2>/dev/null); do
        log "sd-cli PID $p wird gezwungen beendet"
        kill -KILL "$p" 2>/dev/null
      done
      kill -KILL "$fluxpid" 2>/dev/null
      FLUX_OK=0
      return 1
    fi
  done
}

# Bilder benennen, Größe und Checksumme melden, Duplikate erkennen.
# Absicht: die Checksummen stehen schon in der Ausgabe des Hauptaufrufs. Wer das Skript
# benutzt - Horst oder Claude - braucht danach KEINEN eigenen ls- und md5sum-Aufruf mehr,
# um zu sehen, dass wirklich verschiedene Bilder entstanden sind. Ein Bild ansehen soll
# und muss niemand: der Nutzer sieht die Bilder selbst, früher als jeder Assistent.
report_images() {
  local titel=${1:-"Bild(er)"} d summe seen="" dup=0 n=0 fehlt="" block=""
  local -a probe=()
  # Es wird nur gezählt, was DIESER Durchgang bestellt hat — kein Namens-Glob mehr. Der
  # Glob hätte Bilder aus früheren Läufen mitgezählt (name.png, name_0.png, name_1.png …),
  # und der rm, der das früher verhinderte, löscht jetzt nichts mehr. sd-cli nimmt die
  # Endung ab und hängt sie wieder an: ein Bild -> basis.png, mehrere -> basis_0.png …
  if [ "$ANZAHL" -le 1 ]; then
    probe=("$IMG_PATH")
  else
    local j
    for j in $(seq 0 $((ANZAHL - 1))); do probe+=("${IMG_PATH%.png}_$j.png"); done
  fi

  while read -r d; do
    if [ ! -f "$d" ]; then fehlt="$fehlt $d"; continue; fi
    n=$((n + 1))
    summe="$(md5sum "$d" 2>/dev/null | cut -d' ' -f1)"
    # Der Umbruch steht ABSICHTLICH außerhalb der Substitution: $( ) wirft das
    # abschließende \n von printf weg, und dann kleben alle Zeilen aneinander.
    block="$block$(printf '         %s  (%s Bytes)  md5 %s' "$d" "$(stat -c %s "$d" 2>/dev/null)" "$summe")"$'\n'
    case " $seen " in *" $summe "*) dup=$((dup + 1)) ;; esac
    seen="$seen $summe"
  done < <(printf '%s\n' "${probe[@]}")

  if [ "$n" = 0 ]; then
    log "$titel: FEHLEN"
    BERICHT="$BERICHT     $titel: FEHLEN — keine der bestellten Dateien gefunden:"$'\n'
    for d in "${probe[@]}"; do BERICHT="$BERICHT         $d"$'\n'; done
    return 1
  fi

  BERICHT="$BERICHT     $titel:"$'\n'
  log "$titel:"
  printf '%s' "$block" | tee -a "$LOG"
  BERICHT="$BERICHT$block"

  if [ -n "$fehlt" ]; then
    log "WARNUNG: bestellt, aber nicht gefunden:$fehlt"
    BERICHT="$BERICHT         WARNUNG: nicht gefunden:$fehlt"$'\n'
  fi
  if [ "$dup" -gt 0 ]; then
    log "WARNUNG: $dup Bild(er) mit gleicher Checksumme - dasselbe Bild mehrfach"
    BERICHT="$BERICHT         WARNUNG: $dup Bild(er) mit gleicher Checksumme"$'\n'
  elif [ "$n" -gt 1 ]; then
    # Bei EINEM Bild ist "alle verschieden" eine leere Aussage - dann bleibt sie weg.
    log "alle $n Checksummen verschieden - es sind verschiedene Bilder"
  fi
  [ "$n" -lt "$ANZAHL" ] && log "nur $n von $ANZAHL bestellten Bildern gefunden"
  return 0
}

# Woran zu erkennen ist, dass der Text-Server wieder FERTIG ist — gefragt wird das geladene
# Modell, nicht der Port. Beide Server halten den Port nämlich offen, bevor ihr Modell da ist:
# llama.cpp startet den HTTP-Server ausdrücklich vor der Modell-Ladung, um /health bedienen zu
# können (tools/server/server.cpp), und antwortet dort mit 503 „Loading model", erst mit 200,
# wenn geladen ist (tools/server/README.md, GET /health). Strata antwortet auf /health immer
# mit 200 — dort sagt erst das Feld „loaded": true, dass das Modell wirklich da ist
# (serve/server.py, /health-Handler). Ollama und LM Studio haben keinen /health-Endpunkt, für
# sie ist /v1/models die Sonde — dieselbe, die auch die Einrichtungsroutine benutzt.
sonden_text() {
  case "$MASCHINE_ENGINE" in
    ollama | lmstudio) printf '/v1/models' ;;
    strata)            printf '/health (mit „loaded\": true)' ;;
    *)                 printf '/health' ;;
  esac
}

server_modell_da() {   # 0 = das Modell ist da und bedient, 1 = noch nicht
  local antwort
  case "$MASCHINE_ENGINE" in
    ollama | lmstudio)
      curl -fs --max-time 4 "http://127.0.0.1:$MASCHINE_PORT/v1/models" >/dev/null 2>&1
      ;;
    strata)
      antwort=$(curl -fs --max-time 4 "http://127.0.0.1:$MASCHINE_PORT/health" 2>/dev/null) || return 1
      case "$antwort" in
        *'"loaded": true'* | *'"loaded":true'*) return 0 ;;
        *) return 1 ;;
      esac
      ;;
    *)
      # llama.cpp: 503, solange geladen wird — curl -f lässt eine 503 durchfallen
      curl -fs --max-time 4 "http://127.0.0.1:$MASCHINE_PORT/health" >/dev/null 2>&1
      ;;
  esac
}

server_start() {
  log "Text-Server neu starten"
  # KEIN wartendes Rest-Subshell hinterlassen. Ein Subshell wartet beim Exit auf seine
  # Hintergrund-Kinder - die Haupt-Shell des Skripts tut das nicht. So ein Rest-Subshell
  # behält argv und die Ausgabe-Pipes des Skripts: Horsts run_shell sieht dann nie das
  # Ende der Ausgabe und hängt für immer (genau das ist am 6.11. passiert).
  # Der Trick: das hinterlegte Subshell exec't direkt in den Server, es bleibt kein bash übrig.
  local -a teile=()
  local gestartet=""
  if [ -n "$MASCHINE_STARTBEFEHL" ]; then
    # Der Befehl ist beim Einrichten abgelesen und mit %q quotiert worden — eval setzt
    # daraus die Wortliste zusammen, auch bei Pfaden mit Leerzeichen.
    eval "teile=($MASCHINE_STARTBEFEHL)"
    log "Startbefehl: ${teile[*]}"
    ( exec setsid nohup "${teile[@]}" >> "$STRATALOG" 2>&1 ) &
    gestartet=$!                     # das Subshell ist jetzt der Server selbst (exec)
    disown 2>/dev/null
  elif [ "$MASCHINE_ENGINE" = llama ] && llama_unit_da; then
    log "Dienst anlaufen lassen: systemctl --user start llama-server.service"
    systemctl --user start llama-server.service 2>&1 | tee -a "$LOG"
  else
    log "WARNUNG: kein Startbefehl gefunden — der Text-Server muss von Hand anlaufen"
    log "         Strata: 'strata launch' · llama.cpp: 'systemctl --user start llama-server.service'"
  fi

  # Der Server wird nicht nach einer festen Uhr freigegeben, sondern in dem Moment, in dem er
  # sein Modell selbst meldet. Eine feste Uhr ist in beide Richtungen falsch: sie hält einen
  # schnellen Start unnötig auf und gibt einen langsamen frei, obwohl noch gar nichts bedient.
  # Der Port allein reicht nicht — siehe sonden_text().
  if command -v curl >/dev/null 2>&1; then
    log "Text-Server abwarten: gefragt wird $(sonden_text), Obergrenze ${SERVER_WARTEN_MAX}s"
    local gewartet=0
    while :; do
      if server_modell_da; then
        log "Text-Server meldet sein Modell nach ${gewartet}s"
        break
      fi
      # Der gestartete Prozess ist weg, ohne dass etwas antwortet: da kommt nichts mehr an,
      # und weiterwarten hielte den Rechner nur unnötig besetzt.
      if [ -n "$gestartet" ] && ! kill -0 "$gestartet" 2>/dev/null; then
        log "WARNUNG: der gestartete Text-Server (PID $gestartet) ist nach ${gewartet}s weg - Details in $STRATALOG"
        tail -15 "$STRATALOG" 2>/dev/null | tee -a "$LOG"
        break
      fi
      if [ "$gewartet" -ge "$SERVER_WARTEN_MAX" ]; then
        log "WARNUNG: nach ${gewartet}s meldet der Text-Server sein Modell nicht - Details in $STRATALOG"
        tail -15 "$STRATALOG" 2>/dev/null | tee -a "$LOG"
        break
      fi
      sleep "$SERVER_WARTEN_TAKT"
      gewartet=$((gewartet + SERVER_WARTEN_TAKT))
    done
  else
    # Ohne curl ist keine Sonde möglich: dann bleibt es beim alten einen Male nach 40s.
    log "kein curl auf diesem Rechner — der Text-Server wird nach 40s nur einmal geprüft"
    sleep 40
  fi

  local pid
  if pid="$(server_pid)"; then
    log "Text-Server läuft wieder, PID $pid"
  else
    log "WARNUNG: kein Text-Server-Prozess gefunden - Details in $STRATALOG"
    tail -15 "$STRATALOG" 2>/dev/null | tee -a "$LOG"
  fi

  if (exec 3<>"/dev/tcp/127.0.0.1/$MASCHINE_PORT") 2>/dev/null; then
    log "Port $MASCHINE_PORT antwortet"
  else
    log "WARNUNG: Port $MASCHINE_PORT antwortet nicht"
  fi
}

write_status() {
  # Die Prompte werden vor der Gruppe aufgelistet, weil in ihr nur Ausgaben landen.
  # Umbrüche in einer Prompt-Datei würden die Liste sonst zerreißen.
  local i t kurzt=""
  for i in "${!PROMPT_TEXT[@]}"; do
    t="${PROMPT_TEXT[$i]//$'\n'/ }"
    kurzt="$kurzt$(printf '  %d) %s  <-  %s' "$((i + 1))" "${NAMEN[$i]:-${BASISNAME[$i]}.png}" "${t:0:160}")"$'\n'
  done
  {
    echo "=== flux-umschalter, Lauf $STAMP ==="
    if [ "${#PROMPT_TEXT[@]}" -gt 1 ]; then
      echo "Prompte:  ${#PROMPT_TEXT[@]} — alle in EINEM Umschalt-Vorgang"
      printf '%s' "$kurzt"
    else
      echo "Prompt:   $PROMPT"
      echo "Basisname: $IMG_PATH"
    fi
    echo "Bestellt: ${ANZAHL} Bild(er) je Prompt, ${STEPS} Steps, ${BESTELLT_MASS}"
    if [ -n "$INIT_IMG" ]; then echo "Vorlage:  $INIT_IMG (Stärke $STRENGTH)"; else echo "Vorlage:  keine"; fi
    if [ -n "$VORLAGEN_MASS" ]; then echo "Benutzt: ${WIDTH}x${HEIGHT}  (${VORLAGEN_MASS})"; fi
    if [ -n "$BERICHT" ]; then printf '%s' "$BERICHT"; else echo "Bild(er): FEHLEN"; fi
    if [ "$FLUX_OK" = 1 ]; then echo "FLUX:        fertig"; else echo "FLUX:        fehlgeschlagen"; fi
    if [ -n "$FEHLER" ]; then echo "Fehlgeschlagene Durchgänge:"; printf '%s' "$FEHLER"; fi
    if server_pid >/dev/null 2>&1; then echo "Text-Server: läuft"; else echo "Text-Server: läuft NICHT"; fi
    echo "Logs:    $LOG"
    for i in "${FLUXLOGS[@]}"; do echo "         $i"; done
    echo "         $STRATALOG"
    echo
  } >> "$STATUS"
}

# --- Hauptablauf ------------------------------------------------------------------
# Die Prompte sind weiter oben schon gelesen und geprüft (auch die aus Dateien) — bevor
# hier der Text-Server zum ersten Mal angehalten wird.
if [ "${#PROMPT_TEXT[@]}" = 0 ]; then
  usage >&2
  exit 1
fi

# Erst prüfen, dann den Server stoppen. Ein Lauf, der die Bildrechnung gar nicht starten
# kann, würde den Server grundlos für eine halbe Minute abschalten.
if [ -z "$MASCHINE_ENGINE" ] || [ -z "$MASCHINE_SD_CLI" ] || [ -z "$MASCHINE_FLUX_DIFFUSION" ] ||
   [ -z "$MASCHINE_FLUX_ENCODER" ] || [ -z "$MASCHINE_FLUX_VAE" ]; then
  echo "Bild-Erzeugung ist auf diesem Rechner nicht eingerichtet — das Einrichtungsskript kann sie nachrüsten." >&2
  echo "Ungefüllt im Maschinenblock: Engine='$MASCHINE_ENGINE' sd-cli='$MASCHINE_SD_CLI' Diffusion='$MASCHINE_FLUX_DIFFUSION' Textencoder='$MASCHINE_FLUX_ENCODER' VAE='$MASCHINE_FLUX_VAE'" >&2
  exit 1
fi
if [ ! -x "$MASCHINE_SD_CLI" ]; then
  echo "sd-cli fehlt oder ist nicht ausführbar: $MASCHINE_SD_CLI" >&2
  echo "Die Bild-Erzeugung kann nachgerüstet werden — das Einrichtungsskript baut sie." >&2
  exit 1
fi
for d in "$FLUX_DIFFUSION" "$FLUX_ENCODER_DATEI" "$FLUX_VAE"; do
  [ -f "$d" ] || { echo "FLUX-Modell fehlt: $d" >&2; exit 1; }
done
if [ -n "$FLUX_MMPROJ_DATEI" ] && [ ! -f "$FLUX_MMPROJ_DATEI" ]; then
  echo "Vision-Stück zum Textencoder fehlt: $FLUX_MMPROJ_DATEI" >&2; exit 1
fi

mkdir -p "$RUN_DIR"
mkdir -p "$FLUX_DIR"
log "=== Umschalter startet ==="
log "Engine:  $MASCHINE_ENGINE   Modellordner: $MASCHINE_MODELLORDNER   FLUX-Ordner: $MASCHINE_FLUX_ORDNER"
log "Bauteile: Diffusion $FLUX_DIFFUSION · Textencoder $FLUX_ENCODER_DATEI · VAE $FLUX_VAE"
[ -n "$FLUX_MMPROJ_DATEI" ] && log "Vision-Stück: $FLUX_MMPROJ_DATEI"
log "vorher:  VRAM frei $(free_vram_mib) MiB,  RAM verfügbar $(free_ram_mib) MiB"
if [ "${#PROMPT_TEXT[@]}" -gt 1 ]; then
  GESAMT=$(awk -v e="$ERWARTET" -v n="${#PROMPT_TEXT[@]}" 'BEGIN{printf "%d", n * e}')
  log "Prompte:  ${#PROMPT_TEXT[@]} Stück — dafür hält der Text-Server nur EIN Mal an und kommt EIN Mal zurück"
  log "vorgesehen: ${#PROMPT_TEXT[@]} × ~${ERWARTET}s Bildrechnung = ~${GESAMT}s, je ${ANZAHL} Bild(er) bei ${STEPS} Steps und ${WIDTH}x${HEIGHT}"
fi

server_stop
cleanup_children
wait_for_gpu
log "danach:  VRAM frei $(free_vram_mib) MiB,  RAM verfügbar $(free_ram_mib) MiB"

# --- Bildrechnung -----------------------------------------------------------------
# Pro Prompt ein eigener sd-cli-Durchgang, aber EIN Umschalt-Vorgang: der Text-Server bleibt
# während aller Durchgänge unten. Sechs Prompte kosten damit sechsmal Bildrechnung und einmal
# Umschalten — nicht sechsmal beides. Scheitert ein Durchgang, werden die übrigen trotzdem
# gerechnet und am Ende zusammen gemeldet; der Text-Server kommt in jedem Fall zurück.
for i in "${!PROMPT_TEXT[@]}"; do
  if [ "$i" -gt 0 ]; then
    sd_cli_beenden
    cleanup_children
    wait_for_gpu
  fi
  PROMPT="${PROMPT_TEXT[$i]}"
  if ! name_vergeben "${BASISNAME[$i]}"; then
    FLUX_OK=0
    FEHLER="$FEHLER$(printf '         Durchgang %d/%d (%s): kein freier Name in %s gefunden.' "$((i + 1))" "${#PROMPT_TEXT[@]}" "${BASISNAME[$i]}" "$FLUX_DIR")"$'\n'
    continue
  fi
  NAMEN+=("$IMG_NAME")
  if [ "${#PROMPT_TEXT[@]}" -gt 1 ]; then
    # Ein Log pro Durchgang: die Fertigerkennung liest die letzte "N/N images saved"-Zeile,
    # und die wäre im gemeinsamen Log die des vorherigen Durchgangs.
    FLUXLOG="$RUN_DIR/flux-$STAMP-$((i + 1)).log"
  fi
  FLUXLOGS+=("$FLUXLOG")
  T="${PROMPT//$'\n'/ }"
  [ "${#PROMPT_TEXT[@]}" -gt 1 ] && log "--- Durchgang $((i + 1))/${#PROMPT_TEXT[@]}: ${T:0:200}"
  FLUX_OK=0
  run_flux
  if [ "${#PROMPT_TEXT[@]}" -gt 1 ]; then
    report_images "Bild(er) zu Durchgang $((i + 1))/${#PROMPT_TEXT[@]}  $IMG_NAME" || FLUX_OK=0
  else
    report_images || FLUX_OK=0
  fi
  if [ "$FLUX_OK" != 1 ]; then
    FEHLER="$FEHLER$(printf '         Durchgang %d/%d (%s) ist fehlgeschlagen.' "$((i + 1))" "${#PROMPT_TEXT[@]}" "$IMG_NAME")"$'\n'
    if [ "$i" -lt $(( ${#PROMPT_TEXT[@]} - 1 )) ]; then
      log "Durchgang $((i + 1)) fehlgeschlagen — die übrigen werden trotzdem gerechnet."
    fi
  fi
done
# Fertig gilt nur, wenn jeder Durchgang fertig wurde — einer, der fehlt, ist ein Fehler.
FLUX_OK=1
if [ -n "$FEHLER" ]; then
  FLUX_OK=0
  log "Fehlgeschlagene Durchgänge:"
  printf '%s' "$FEHLER" | tee -a "$LOG"
fi

# Der Text-Server kommt immer zurück, gleich ob FLUX erfolgreich war — aber erst wenn
# sd-cli wirklich weg ist, sonst stehen sich beide an derselben Karte im Weg.
sd_cli_beenden
server_start

write_status
log "=== fertig ==="
[ "$FLUX_OK" = 1 ] && exit 0 || exit 2
