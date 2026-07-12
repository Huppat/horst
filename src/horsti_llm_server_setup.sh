#!/usr/bin/env bash
# Horsti: lokalen KI-Server (llama.cpp + Modell) automatisch einrichten — komplett
# ohne KI-Beteiligung.
#
# Erkennt Hardware (NVIDIA/AMD/CPU, VRAM/RAM), kompiliert llama.cpp mit dem
# passenden Backend, lädt ein tool-fähiges Modell passend zur Speichergröße und
# startet den Server einmalig zum Test. Läuft als normaler Benutzer, ruft sudo nur
# für die Build-Abhängigkeiten auf. Idempotent: erneutes Ausführen überspringt
# bereits erledigte Schritte (Build vorhanden → git pull, Modell vorhanden → kein
# erneuter Download, Server läuft schon → nur verifizieren).
#
# WICHTIG: Kein Autostart-Eintrag — ~/bin/ki-server.sh ist rein manuell gedacht.
#
# Test-Schalter (nur für Entwicklung):
#   HORSTI_LLMSETUP_TEST=cuda|vulkan|cpu   erzwingt einen Hardware-Pfad
#   HORSTI_LLMSETUP_VRAM_MB=<n>            erzwingt eine VRAM-Größe (MB)
#   HORSTI_LLMSETUP_RAM_MB=<n>             erzwingt eine RAM-Größe (MB, nur CPU-Pfad)
#   HORSTI_LLMSETUP_INSTALL_DIR=<pfad>     erzwingt den Server-Ordner (llama.cpp-Build)
#   HORSTI_LLMSETUP_MODEL_DIR=<pfad>       erzwingt den Modell-Ordner
#   HORSTI_LLMSETUP_DRYRUN=1               druckt verändernde Befehle statt sie
#                                           auszuführen (URL-/Platzprüfung bleibt live)
#
# Exit-Codes: 0 = ok · 3 = Fehler

set -u
LOG="$HOME/horsti-llm-server-setup.log"
exec > >(tee -a "$LOG") 2>&1

C_GRN='\033[1;32m'; C_YEL='\033[1;33m'; C_RED='\033[1;31m'; C_OFF='\033[0m'
say()  { echo -e "$1"; }
ok()   { say "${C_GRN}✔${C_OFF} $1"; }
warn() { say "${C_YEL}⚠${C_OFF} $1"; }
fail() { say "${C_RED}✘${C_OFF} $1"; }

finish() {
    echo
    read -r -p "Fertig — Enter zum Schließen." _ 2>/dev/null || true
    exit "${1:-0}"
}

run() {
    if [ "${HORSTI_LLMSETUP_DRYRUN:-0}" = "1" ]; then
        say "  [Trockenlauf] $*"
        return 0
    fi
    "$@"
}

info_dialog() {
    # $1=Text — kleines Hinweisfenster VOR einer Auswahl, damit klar ist, was
    # als Nächstes kommt. Best effort: im Trockenlauf und ohne Zenity entfällt
    # das Fenster, der Text geht dann stattdessen als normale Zeile ins Log.
    [ -n "${HORSTI_LLMSETUP_DRYRUN:-}" ] && return 0
    if command -v zenity >/dev/null 2>&1; then
        zenity --info --title="Horsti: Lokalen KI-Server einrichten" --text="$1" --width=420 2>/dev/null || true
    else
        say "$1"
    fi
}

say "══════════════════════════════════════════════════════════"
say " Horsti: Lokalen KI-Server einrichten (llama.cpp)"
say " Protokoll: $LOG  ·  $(date '+%d.%m.%Y %H:%M')"
say "══════════════════════════════════════════════════════════"
echo

# ── 0. Umgebung ──────────────────────────────────────────────────────────────
if ! command -v apt-get >/dev/null 2>&1; then
    fail "Dieses Skript unterstützt nur Debian/Ubuntu/Mint (apt nicht gefunden)."
    finish 3
fi

# ── 1. Hardware erkennen ─────────────────────────────────────────────────────
# Alle GPUs im System sammeln (nicht nur "gibt's NVIDIA ja/nein") — bei
# mehreren Karten (z.B. eine starke NVIDIA fürs Hauptmodell + eine ältere AMD,
# die für ganz andere Zwecke reserviert ist) muss der Nutzer wählen, welche
# DIESER Server nutzen soll, statt dass eine feste Prioritätsreihenfolge
# automatisch entscheidet.
BACKEND="${HORSTI_LLMSETUP_TEST:-}"
ROCM_ELIGIBLE=0
if [ -z "$BACKEND" ]; then
    GPU_LABELS=()
    GPU_VENDORS=()
    if command -v nvidia-smi >/dev/null 2>&1; then
        while IFS= read -r line; do
            [ -n "$line" ] && GPU_LABELS+=("$line") && GPU_VENDORS+=("nvidia")
        done < <(nvidia-smi -L 2>/dev/null)
    fi
    while IFS= read -r line; do
        [ -n "$line" ] && GPU_LABELS+=("$line") && GPU_VENDORS+=("amd")
    done < <(lspci -nn 2>/dev/null | grep -iE 'vga|3d' | grep -i amd)
    GPU_COUNT="${#GPU_LABELS[@]}"

    CHOSEN_IDX=0
    if [ "$GPU_COUNT" -gt 1 ]; then
        info_dialog "Es wurden mehrere Grafikkarten gefunden. Wähle, welche dieser lokale KI-Server nutzen soll."
        ZGPU=()
        for i in "${!GPU_LABELS[@]}"; do
            sel=FALSE
            [ "$i" = "0" ] && sel=TRUE
            ZGPU+=("$sel" "${GPU_LABELS[$i]}" "$i")
        done
        if [ -n "${HORSTI_LLMSETUP_DRYRUN:-}" ]; then
            CHOSEN_IDX=0
        elif command -v zenity >/dev/null 2>&1; then
            CHOSEN_IDX="$(zenity --list --radiolist \
                --title="Welche Grafikkarte soll dieser KI-Server nutzen?" \
                --width=700 --height=300 \
                --column="" --column="Grafikkarte" --column="idx" \
                --hide-column=3 --print-column=3 \
                "${ZGPU[@]}" 2>/dev/null || true)"
            [ -z "$CHOSEN_IDX" ] && CHOSEN_IDX=0
        elif [ -t 0 ]; then
            echo
            say "Mehrere Grafikkarten gefunden — welche soll dieser KI-Server nutzen?"
            for i in "${!GPU_LABELS[@]}"; do
                say "  $((i+1))) ${GPU_LABELS[$i]}"
            done
            read -r -p "Nummer wählen [1]: " REPLY || true
            REPLY="${REPLY:-1}"
            CHOSEN_IDX=$((REPLY-1))
            { [ "$CHOSEN_IDX" -ge 0 ] && [ "$CHOSEN_IDX" -lt "$GPU_COUNT" ]; } || CHOSEN_IDX=0
        fi
    fi

    if [ "$GPU_COUNT" = "0" ]; then
        BACKEND="cpu"
    elif [ "${GPU_VENDORS[$CHOSEN_IDX]}" = "nvidia" ]; then
        BACKEND="cuda"
    else
        BACKEND="vulkan"
        # ROCm wäre ab RDNA2 (RX 6000er) aufwärts theoretisch schneller, braucht
        # aber eine eigene ROCm-Installation (eigenes Apt-Repo, analog zum
        # NVIDIA-CUDA-Repo) — noch nicht automatisiert. Bis dahin bewusst
        # Vulkan als zuverlässiger, funktionierender Standard für ALLE
        # AMD-Karten, auch neuere.
        echo "${GPU_LABELS[$CHOSEN_IDX]}" | grep -qiE 'RX (6|7|9)[0-9]{3}' && ROCM_ELIGIBLE=1
    fi
fi

MEM_MB=""
case "$BACKEND" in
    cuda)
        MEM_MB="${HORSTI_LLMSETUP_VRAM_MB:-}"
        if [ -z "$MEM_MB" ]; then
            MEM_MB="$(nvidia-smi --query-gpu=memory.total --format=csv,noheader,nounits 2>/dev/null | head -1)"
        fi
        ok "NVIDIA-GPU erkannt — CUDA-Build, ${MEM_MB:-?} MB VRAM."
        ;;
    vulkan)
        MEM_MB="${HORSTI_LLMSETUP_VRAM_MB:-}"
        if [ -z "$MEM_MB" ]; then
            VRAM_FILE="$(ls /sys/class/drm/card*/device/mem_info_vram_total 2>/dev/null | head -1)"
            [ -n "$VRAM_FILE" ] && MEM_MB="$(( $(cat "$VRAM_FILE") / 1024 / 1024 ))"
        fi
        ok "AMD-GPU erkannt — Vulkan-Build, ${MEM_MB:-?} MB VRAM."
        if [ "$ROCM_ELIGIBLE" = "1" ]; then
            warn "Diese Karte könnte mit ROCm schneller laufen — das ist noch nicht"
            warn "automatisiert, Horsti nutzt hier bewusst das zuverlässige Vulkan."
        fi
        ;;
    cpu)
        MEM_MB="${HORSTI_LLMSETUP_RAM_MB:-}"
        if [ -z "$MEM_MB" ]; then
            MEM_MB="$(( $(grep MemTotal /proc/meminfo | awk '{print $2}') / 1024 ))"
        fi
        warn "Keine unterstützte GPU erkannt — CPU-Build (langsamer), ${MEM_MB:-?} MB RAM."
        ;;
esac
MEM_MB="${MEM_MB:-0}"

# System-RAM unabhängig vom Backend (auch bei GPU-Systemen relevant, z.B. für
# --mlock/--cache-ram weiter unten).
TOTAL_RAM_MB="${HORSTI_LLMSETUP_RAM_MB:-}"
if [ -z "$TOTAL_RAM_MB" ]; then
    TOTAL_RAM_MB="$(( $(grep MemTotal /proc/meminfo | awk '{print $2}') / 1024 ))"
fi

# ── 2. Zielordner wählen ─────────────────────────────────────────────────────
# Server-Ordner (llama.cpp-Build) und Modell-Ordner sind zwei unabhängige Orte
# (z.B. liegt das Modell oft auf einer separaten/größeren Platte) — deshalb
# ZWEI getrennte Ordnerauswahlfenster, keine erzwungene Unterebene. Kommt VOR
# der Modellwahl, damit der Modell-Ordner auf vorhandene Modelle geprüft
# werden kann, bevor irgendwas heruntergeladen wird.
pick_folder() {
    # $1=Titel  $2=Env-Override-Variablenname  $3=Ergebnisvariablenname
    local title="$1" override_var="$2" result_var="$3" chosen
    chosen="$(eval "echo \"\${$override_var:-}\"")"
    if [ -z "$chosen" ]; then
        if [ -n "${HORSTI_LLMSETUP_DRYRUN:-}" ]; then
            chosen="$HOME"
        elif command -v zenity >/dev/null 2>&1; then
            chosen="$(zenity --file-selection --directory --title="$title" --filename="$HOME/" 2>/dev/null || true)"
            [ -z "$chosen" ] && chosen="$HOME"
        elif [ -t 0 ]; then
            read -r -p "$title [$HOME]: " chosen || true
            chosen="${chosen:-$HOME}"
        else
            chosen="$HOME"
        fi
    fi
    mkdir -p "$chosen" || { fail "Ordner konnte nicht angelegt werden: $chosen"; finish 3; }
    eval "$result_var=\"\$chosen\""
}

info_dialog "Als Nächstes wählst du den Ordner, in dem der lokale KI-Server (llama.cpp) installiert/gebaut werden soll (Schritt 1 von 2). Darin wird ein Unterordner »llama.cpp« angelegt."
pick_folder "(1/2) Server-Ordner wählen" HORSTI_LLMSETUP_INSTALL_DIR INSTALL_DIR
ok "Server-Ordner: $INSTALL_DIR (llama.cpp landet darin)"

info_dialog "Jetzt wählst du den Ordner, in dem deine KI-Modelle liegen bzw. gespeichert werden sollen (Schritt 2 von 2). Das darf ein ganz anderer Ordner sein als eben, z.B. eine separate/größere Platte."
pick_folder "(2/2) Modell-Ordner wählen" HORSTI_LLMSETUP_MODEL_DIR MODEL_DIR
ok "Modell-Ordner: $MODEL_DIR"

# ── 3. Modell wählen ─────────────────────────────────────────────────────────
# Fester Katalog (Stand 2026-07, unsloth-Repos) statt web_search. Falls eine URL
# 404 liefert (Repo umbenannt/entfernt), meldet Schritt 4 das klar mit Dateiname
# und Skriptpfad — dann hier die passende TIER_URL manuell aktualisieren.
TIER_NAME=(  "Qwen3-4B"                 "Qwen3-8B"                 "Qwen3-14B"                  "Qwen3.6-35B-A3B (MoE)" )
TIER_MINMEM=( 0                          6000                       10000                        12000 )
TIER_URL=(   "https://huggingface.co/unsloth/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-UD-Q4_K_XL.gguf" \
             "https://huggingface.co/unsloth/Qwen3-8B-GGUF/resolve/main/Qwen3-8B-UD-Q4_K_XL.gguf" \
             "https://huggingface.co/unsloth/Qwen3-14B-GGUF/resolve/main/Qwen3-14B-UD-Q4_K_XL.gguf" \
             "https://huggingface.co/unsloth/Qwen3.6-35B-A3B-GGUF/resolve/main/Qwen3.6-35B-A3B-MXFP4_MOE.gguf" )
TIER_FILE=(  "Qwen3-4B-UD-Q4_K_XL.gguf" "Qwen3-8B-UD-Q4_K_XL.gguf" "Qwen3-14B-UD-Q4_K_XL.gguf"  "Qwen3.6-35B-A3B-MXFP4_MOE.gguf" )
TIER_CTX=(    32768                     65536                      65536                        102400 )
TIER_NEED_MB=( 2500                     5000                       9500                         22600 )
TIER_MMPROJ_URL=( "" "" "" "https://huggingface.co/unsloth/Qwen3.6-35B-A3B-GGUF/resolve/main/mmproj-BF16.gguf" )
TIER_MMPROJ_FILE=( "" "" "" "mmproj-BF16.gguf" )
# --n-cpu-moe gilt nur für MoE-Modelle wie die 35B-Stufe. Eigener
# Dauerbetrieb-Test des Nutzers auf 12GB-VRAM-Hardware: MXFP4_MOE schlägt
# UD-Q4_K_M hier klar (siehe Notiz lokales-modell-12gb-vram-qualitaet), Werte
# 1:1 aus seinem selbst getunten Startbefehl für 12GB-VRAM-Karten übernommen.
TIER_NCPUMOE=( "" "" "" 32 )

RECOMMENDED_IDX=0
for i in "${!TIER_MINMEM[@]}"; do
    [ "$MEM_MB" -ge "${TIER_MINMEM[$i]}" ] && RECOMMENDED_IDX=$i
done

# Vorhandene .gguf-Dateien im Zielordner, die zu keiner der vier Stufen exakt
# passen (eigene/manuell heruntergeladene Modelle) — mmproj-Dateien zählen
# nicht als Hauptmodell.
EXISTING_FILES=()
if [ -d "$MODEL_DIR" ]; then
    while IFS= read -r -d '' f; do
        bn="$(basename "$f")"
        is_tier=0
        for tf in "${TIER_FILE[@]}"; do
            [ "$bn" = "$tf" ] && is_tier=1 && break
        done
        [ "$is_tier" = "0" ] && EXISTING_FILES+=("$bn")
    done < <(find "$MODEL_DIR" -maxdepth 1 -iname "*.gguf" ! -iname "mmproj-*" -print0 2>/dev/null | sort -z)
fi

# Menü zusammenbauen: vorhandene eigene Modelle, die vier Stufen (empfohlene
# markiert, bereits heruntergeladene entsprechend beschriftet), zuletzt die
# Ollama/LM-Studio-Alternative.
ZROWS=()
for f in "${EXISTING_FILES[@]}"; do
    ZROWS+=(FALSE "Vorhandenes Modell: $f" "existing:$f")
done
for i in "${!TIER_NAME[@]}"; do
    label="${TIER_NAME[$i]}"
    [ -f "$MODEL_DIR/${TIER_FILE[$i]}" ] && label="$label (bereits heruntergeladen)"
    sel=FALSE
    if [ "$i" = "$RECOMMENDED_IDX" ]; then
        label="$label — empfohlen für diese Hardware"
        sel=TRUE
    fi
    ZROWS+=("$sel" "$label" "tier:$i")
done
ZROWS+=(FALSE "Ich installiere lieber Ollama oder LM Studio" "external")

info_dialog "Jetzt kannst du wählen, welches KI-Modell genutzt werden soll — ein im Modell-Ordner bereits gefundenes, eine der automatischen Download-Stufen, oder stattdessen Ollama/LM Studio."

CHOSEN_TAG=""
if [ -n "${HORSTI_LLMSETUP_DRYRUN:-}" ]; then
    CHOSEN_TAG="tier:$RECOMMENDED_IDX"
elif command -v zenity >/dev/null 2>&1; then
    CHOSEN_TAG="$(zenity --list --radiolist \
        --title="Welches KI-Modell soll Horsti nutzen?" \
        --text="Modell-Ordner: $MODEL_DIR" \
        --width=700 --height=400 \
        --column="" --column="Option" --column="tag" \
        --hide-column=3 --print-column=3 \
        "${ZROWS[@]}" 2>/dev/null || true)"
    [ -z "$CHOSEN_TAG" ] && CHOSEN_TAG="tier:$RECOMMENDED_IDX"
elif [ -t 0 ]; then
    echo
    say "Welches KI-Modell soll Horsti nutzen? (Modell-Ordner: $MODEL_DIR)"
    MENU_TAGS=()
    n=1
    rec_no=1
    for ((k=0; k<${#ZROWS[@]}; k+=3)); do
        label="${ZROWS[$((k+1))]}"
        tag="${ZROWS[$((k+2))]}"
        MENU_TAGS+=("$tag")
        say "  $n) $label"
        [ "$tag" = "tier:$RECOMMENDED_IDX" ] && rec_no=$n
        n=$((n+1))
    done
    read -r -p "Nummer wählen [$rec_no]: " REPLY || true
    REPLY="${REPLY:-$rec_no}"
    CHOSEN_TAG="${MENU_TAGS[$((REPLY-1))]:-tier:$RECOMMENDED_IDX}"
else
    CHOSEN_TAG="tier:$RECOMMENDED_IDX"
fi

MMPROJ_URL=""
MMPROJ_FILE=""
NCPUMOE=""
case "$CHOSEN_TAG" in
    external)
        say "Alles klar — hol dir Ollama (ollama.com) oder LM Studio (lmstudio.ai)."
        say "Trag danach deren Adresse in Horstis Einstellungen ein (Standard:"
        say "http://127.0.0.1:11434 bzw. :1234)."
        finish 0
        ;;
    existing:*)
        MODEL_FILE="${CHOSEN_TAG#existing:}"
        MODEL_NAME="$MODEL_FILE"
        MODEL_URL=""
        NEED_MB=0
        # Kontextfenster hängt an der VRAM-Größe, nicht an der Modellwahl —
        # denselben Wert nehmen wie die automatisch empfohlene Stufe.
        CTX="${TIER_CTX[$RECOMMENDED_IDX]}"
        # MoE-Erkennung am Dateinamen: "MOE" explizit, oder die "AxB"-Konvention
        # für aktive Parameter (A3B, A4B, A14B, ...) — beides zeigt eine
        # MoE-Architektur an, für die --n-cpu-moe sinnvoll ist.
        if echo "$MODEL_FILE" | grep -qiE 'moe|-a[0-9]+b'; then
            NCPUMOE=32
        fi
        MMPROJ_CANDIDATE="$(find "$MODEL_DIR" -maxdepth 1 -iname 'mmproj-*.gguf' 2>/dev/null | head -1)"
        [ -n "$MMPROJ_CANDIDATE" ] && MMPROJ_FILE="$(basename "$MMPROJ_CANDIDATE")"
        ;;
    tier:*)
        TIDX="${CHOSEN_TAG#tier:}"
        MODEL_NAME="${TIER_NAME[$TIDX]}"
        MODEL_URL="${TIER_URL[$TIDX]}"
        MODEL_FILE="${TIER_FILE[$TIDX]}"
        CTX="${TIER_CTX[$TIDX]}"
        NEED_MB="${TIER_NEED_MB[$TIDX]}"
        MMPROJ_URL="${TIER_MMPROJ_URL[$TIDX]}"
        MMPROJ_FILE="${TIER_MMPROJ_FILE[$TIDX]}"
        NCPUMOE="${TIER_NCPUMOE[$TIDX]}"
        ;;
esac
ok "Gewähltes Modell: $MODEL_NAME (Kontextfenster $CTX)"

MODEL_PATH="$MODEL_DIR/$MODEL_FILE"
MMPROJ_PATH=""
[ -n "$MMPROJ_FILE" ] && MMPROJ_PATH="$MODEL_DIR/$MMPROJ_FILE"

# ── 3a. Vision-Rückfrage (nur falls ein MMproj verfügbar ist) ────────────────
if [ -n "$MMPROJ_FILE" ]; then
    if [ -n "${HORSTI_LLMSETUP_DRYRUN:-}" ]; then
        : # Trockenlauf: Vision bleibt an, damit der Pfad testbar ist.
    elif [ -t 0 ]; then
        echo
        say "Für dieses Modell ist Bilderkennung (Vision) über ein MMproj-Modul"
        say "verfügbar (~900MB extra, falls noch nicht heruntergeladen)."
        say "  ${C_GRN}Vorteil${C_OFF}: Horsti kann dann auch Bilder/Screenshots direkt verstehen."
        say "  ${C_YEL}Nachteil${C_OFF}: belegt zusätzlichen VRAM, der sonst fürs eigentliche"
        say "  Sprachmodell zur Verfügung stünde — kann die Antwortgeschwindigkeit senken."
        echo
        read -r -p "Vision-Unterstützung mit einrichten? [j/N] " REPLY || REPLY="n"
        case "$REPLY" in
            [jJ]*) ;;
            *) MMPROJ_URL=""; MMPROJ_FILE=""; MMPROJ_PATH="" ;;
        esac
    else
        MMPROJ_URL=""
        MMPROJ_FILE=""
        MMPROJ_PATH=""
    fi
fi

# ── 4. URL prüfen & Plattenplatz ─────────────────────────────────────────────
if [ ! -f "$MODEL_PATH" ]; then
    if [ -z "$MODEL_URL" ]; then
        fail "Modell-Datei nicht gefunden: $MODEL_PATH"
        finish 3
    fi
    if ! curl -fsI "$MODEL_URL" >/dev/null 2>&1; then
        fail "Modell-URL nicht erreichbar: $MODEL_URL"
        say  "   Das Modell-Repo wurde vermutlich umbenannt oder entfernt. Bitte in"
        say  "   diesem Skript ($0) die passende TIER_URL manuell aktualisieren."
        finish 3
    fi
    if [ -n "$MMPROJ_URL" ] && ! curl -fsI "$MMPROJ_URL" >/dev/null 2>&1; then
        fail "MMproj-URL nicht erreichbar: $MMPROJ_URL"
        say  "   Bitte in diesem Skript ($0) die passende TIER_MMPROJ_URL manuell aktualisieren."
        finish 3
    fi
    FREE_MB="$(df -Pm "$MODEL_DIR" | awk 'NR==2{print $4}')"
    if [ "$FREE_MB" -lt "$NEED_MB" ]; then
        fail "Zu wenig Plattenplatz: benötigt ~${NEED_MB} MB, frei sind ${FREE_MB} MB."
        finish 3
    fi
    ok "Plattenplatz reicht (${FREE_MB} MB frei, benötigt ~${NEED_MB} MB)."
else
    ok "Modell bereits vorhanden: $MODEL_PATH"
fi

# ── 5. Abhängigkeiten & Build ────────────────────────────────────────────────
say ""
say "Installiere Build-Abhängigkeiten ..."
DEPS="build-essential cmake git libcurl4-openssl-dev"
[ "$BACKEND" = "vulkan" ] && DEPS="$DEPS libvulkan-dev glslang-tools"
run sudo apt-get update -qq
# shellcheck disable=SC2086
run sudo apt-get install -y $DEPS || { fail "Abhängigkeiten konnten nicht installiert werden."; finish 3; }

LLAMA_DIR="$INSTALL_DIR/llama.cpp"
if [ -d "$LLAMA_DIR/.git" ]; then
    say "llama.cpp bereits vorhanden — aktualisiere ..."
    run git -C "$LLAMA_DIR" pull --ff-only || warn "git pull fehlgeschlagen — baue mit vorhandenem Stand weiter."
else
    say "Lade llama.cpp herunter ..."
    run git clone --depth 1 https://github.com/ggml-org/llama.cpp "$LLAMA_DIR" \
        || { fail "Klonen von llama.cpp fehlgeschlagen."; finish 3; }
fi

case "$BACKEND" in
    cuda)   CMAKE_FLAGS="-DGGML_CUDA=ON" ;;
    vulkan) CMAKE_FLAGS="-DGGML_VULKAN=ON" ;;
    *)      CMAKE_FLAGS="" ;;
esac

if [ "$BACKEND" = "cuda" ] && ! command -v nvcc >/dev/null 2>&1; then
    # NVIDIAs Netz-Repo (siehe horsti_nvidia_setup.sh) legt nvcc unter
    # /usr/local/cuda*/bin ab, OHNE das auf den PATH zu setzen — und diese Shell
    # hier ist nicht-interaktiv, liest also auch kein /etc/profile.d. Ohne diesen
    # Fund findet cmake keinen CUDA-Compiler und bricht ab.
    for cuda_bin in /usr/local/cuda/bin /usr/local/cuda-*/bin; do
        if [ -x "$cuda_bin/nvcc" ]; then
            export PATH="$cuda_bin:$PATH"
            break
        fi
    done
    if command -v nvcc >/dev/null 2>&1; then
        export CUDACXX="$(command -v nvcc)"
    else
        warn "nvcc nicht gefunden — cmake wird vermutlich fehlschlagen."
        say  "   Bitte zuerst horsti_nvidia_setup.sh ausführen (CUDA-Compiler einrichten)."
    fi
fi

say "Kompiliere llama.cpp ($BACKEND-Backend, das dauert 10-30 Minuten) ..."
# shellcheck disable=SC2086
run cmake -B "$LLAMA_DIR/build" -S "$LLAMA_DIR" $CMAKE_FLAGS \
    || { fail "cmake-Konfiguration fehlgeschlagen — Details in $LOG."; finish 3; }
run cmake --build "$LLAMA_DIR/build" --config Release -j"$(nproc)" \
    || { fail "Build fehlgeschlagen — Details in $LOG."; finish 3; }
ok "llama.cpp kompiliert: $LLAMA_DIR/build/bin/llama-server"

# ── 6. Modell herunterladen ──────────────────────────────────────────────────
if [ ! -f "$MODEL_PATH" ]; then
    say "Lade Modell $MODEL_NAME herunter (~${NEED_MB} MB) ..."
    run mkdir -p "$MODEL_DIR"
    run curl -fL -C - -o "$MODEL_PATH" "$MODEL_URL" \
        || { fail "Modell-Download fehlgeschlagen — Skript erneut ausführen, um fortzusetzen."; finish 3; }
    ok "Modell heruntergeladen: $MODEL_PATH"
fi
if [ -n "$MMPROJ_PATH" ] && [ ! -f "$MMPROJ_PATH" ]; then
    say "Lade Vision-MMproj herunter ..."
    run curl -fL -C - -o "$MMPROJ_PATH" "$MMPROJ_URL" \
        || { fail "MMproj-Download fehlgeschlagen — Skript erneut ausführen, um fortzusetzen."; finish 3; }
    ok "MMproj heruntergeladen: $MMPROJ_PATH"
fi

# ── 7. Start-Skript anlegen (KEIN Autostart-Eintrag) ────────────────────────
mkdir -p "$HOME/bin"
NGL_FLAG=""
[ "$BACKEND" != "cpu" ] && NGL_FLAG="-ngl 999"
MMPROJ_FLAG=""
IMAGE_TOKENS_FLAG=""
if [ -n "$MMPROJ_PATH" ]; then
    MMPROJ_FLAG="--mmproj \"$MMPROJ_PATH\""
    IMAGE_TOKENS_FLAG="--image-min-tokens 1024"
fi
NCPUMOE_FLAG=""
[ -n "$NCPUMOE" ] && NCPUMOE_FLAG="--n-cpu-moe $NCPUMOE"
# Ab 64GB System-RAM lohnt sich ein zusätzlicher Modell-Cache im RAM
# (--cache-ram) mit gesperrten Seiten (--mlock) — auf kleineren Systemen würde
# das eher RAM knapp machen, statt zu helfen.
RAM_FLAGS=""
[ "$TOTAL_RAM_MB" -ge 65536 ] && RAM_FLAGS="--mlock --cache-ram 20480"
NPROC_COUNT="$(nproc 2>/dev/null || echo 4)"
THREADS_BATCH="$NPROC_COUNT"
THREADS=$(( NPROC_COUNT / 2 ))
[ "$THREADS" -lt 1 ] && THREADS=1
cat > "$HOME/bin/ki-server.sh" <<EOF
#!/usr/bin/env bash
exec "$LLAMA_DIR/build/bin/llama-server" -m "$MODEL_PATH" --jinja $NGL_FLAG $MMPROJ_FLAG $IMAGE_TOKENS_FLAG $NCPUMOE_FLAG \\
    --host 0.0.0.0 --port 8080 \\
    --poll 0 --parallel 1 \\
    --temperature 0.5 \\
    --cache-type-k q8_0 --cache-type-v q8_0 \\
    --reasoning-format auto \\
    -c $CTX --batch-size 1024 --ubatch-size 1024 \\
    --threads $THREADS --threads-batch $THREADS_BATCH \\
    --flash-attn 1 --no-mmap --embeddings --perf $RAM_FLAGS
EOF
chmod +x "$HOME/bin/ki-server.sh"
ok "Start-Skript angelegt: ~/bin/ki-server.sh (rein manuell — kein Autostart)."

# ── 8. Server einmalig starten & prüfen ──────────────────────────────────────
if curl -fs http://127.0.0.1:8080/v1/models >/dev/null 2>&1; then
    ok "Es läuft bereits ein Server auf Port 8080 — kein erneuter Start nötig."
elif [ "${HORSTI_LLMSETUP_DRYRUN:-0}" = "1" ]; then
    say "  [Trockenlauf] nohup $HOME/bin/ki-server.sh"
else
    say "Starte den Server zum ersten Test ..."
    nohup "$HOME/bin/ki-server.sh" >"$HOME/ki-server.log" 2>&1 &
    disown
    STARTED=0
    for _ in $(seq 1 30); do
        if curl -fs http://127.0.0.1:8080/v1/models >/dev/null 2>&1; then
            STARTED=1
            break
        fi
        sleep 2
    done
    if [ "$STARTED" = "1" ]; then
        ok "Server läuft und antwortet auf Port 8080."
    else
        warn "Server ist gestartet, antwortet aber noch nicht — Log: ~/ki-server.log"
    fi
fi

# ── 9. Zusammenfassung ───────────────────────────────────────────────────────
echo
say "══════════════════════════════════════════════════════════"
ok "Einrichtung abgeschlossen: $MODEL_NAME auf $BACKEND-Backend."
say "Horsti nutzt diesen Server automatisch (127.0.0.1:8080 ist bereits die"
say "Standard-Adresse). Falls du zwischenzeitlich auf Cloud (Groq/OpenRouter)"
say "umgestellt hattest: Einstellungen → Lokal → Speichern."
say "Zum späteren manuellen Starten: ~/bin/ki-server.sh (kein Autostart eingerichtet)."
say "══════════════════════════════════════════════════════════"
finish 0
