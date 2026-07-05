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
BACKEND="${HORSTI_LLMSETUP_TEST:-}"
if [ -z "$BACKEND" ]; then
    if command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi -L >/dev/null 2>&1; then
        BACKEND="cuda"
    elif lspci -nn 2>/dev/null | grep -iE 'vga|3d' | grep -qi amd; then
        BACKEND="vulkan"
    else
        BACKEND="cpu"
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

# ── 2. Modell wählen ─────────────────────────────────────────────────────────
# Feste Staffel (Stand 2026-07, unsloth-Repos) statt web_search. Falls eine URL
# 404 liefert (Repo umbenannt/entfernt), meldet Schritt 3 das klar mit Dateiname
# und Skriptpfad — dann hier die MODEL_URL manuell aktualisieren.
if   [ "$MEM_MB" -ge 20000 ]; then
    MODEL_NAME="Qwen3-30B-A3B"
    MODEL_URL="https://huggingface.co/unsloth/Qwen3-30B-A3B-GGUF/resolve/main/Qwen3-30B-A3B-UD-Q4_K_XL.gguf"
    MODEL_FILE="Qwen3-30B-A3B-UD-Q4_K_XL.gguf"
    CTX=65536
    NEED_MB=19000
elif [ "$MEM_MB" -ge 10000 ]; then
    MODEL_NAME="Qwen3-14B"
    MODEL_URL="https://huggingface.co/unsloth/Qwen3-14B-GGUF/resolve/main/Qwen3-14B-UD-Q4_K_XL.gguf"
    MODEL_FILE="Qwen3-14B-UD-Q4_K_XL.gguf"
    CTX=65536
    NEED_MB=9500
elif [ "$MEM_MB" -ge 6000 ]; then
    MODEL_NAME="Qwen3-8B"
    MODEL_URL="https://huggingface.co/unsloth/Qwen3-8B-GGUF/resolve/main/Qwen3-8B-UD-Q4_K_XL.gguf"
    MODEL_FILE="Qwen3-8B-UD-Q4_K_XL.gguf"
    CTX=65536
    NEED_MB=5000
else
    MODEL_NAME="Qwen3-4B"
    MODEL_URL="https://huggingface.co/unsloth/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-UD-Q4_K_XL.gguf"
    MODEL_FILE="Qwen3-4B-UD-Q4_K_XL.gguf"
    CTX=32768
    NEED_MB=2500
fi
ok "Gewähltes Modell: $MODEL_NAME (Kontextfenster $CTX)"

MODEL_DIR="$HOME/modelle"
MODEL_PATH="$MODEL_DIR/$MODEL_FILE"

# ── 3. URL prüfen & Plattenplatz ─────────────────────────────────────────────
if [ ! -f "$MODEL_PATH" ]; then
    if ! curl -fsI "$MODEL_URL" >/dev/null 2>&1; then
        fail "Modell-URL nicht erreichbar: $MODEL_URL"
        say  "   Das Modell-Repo wurde vermutlich umbenannt oder entfernt. Bitte in"
        say  "   diesem Skript ($0) die MODEL_URL für $MODEL_NAME manuell aktualisieren."
        finish 3
    fi
    FREE_MB="$(df -Pm "$HOME" | awk 'NR==2{print $4}')"
    if [ "$FREE_MB" -lt "$NEED_MB" ]; then
        fail "Zu wenig Plattenplatz: benötigt ~${NEED_MB} MB, frei sind ${FREE_MB} MB."
        finish 3
    fi
    ok "Plattenplatz reicht (${FREE_MB} MB frei, benötigt ~${NEED_MB} MB)."
else
    ok "Modell bereits vorhanden: $MODEL_PATH"
fi

# ── 4. Abhängigkeiten & Build ────────────────────────────────────────────────
say ""
say "Installiere Build-Abhängigkeiten ..."
DEPS="build-essential cmake git libcurl4-openssl-dev"
[ "$BACKEND" = "vulkan" ] && DEPS="$DEPS libvulkan-dev glslang-tools"
run sudo apt-get update -qq
# shellcheck disable=SC2086
run sudo apt-get install -y $DEPS || { fail "Abhängigkeiten konnten nicht installiert werden."; finish 3; }

LLAMA_DIR="$HOME/llama.cpp"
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

say "Kompiliere llama.cpp ($BACKEND-Backend, das dauert 10-30 Minuten) ..."
# shellcheck disable=SC2086
run cmake -B "$LLAMA_DIR/build" -S "$LLAMA_DIR" $CMAKE_FLAGS \
    || { fail "cmake-Konfiguration fehlgeschlagen — Details in $LOG."; finish 3; }
run cmake --build "$LLAMA_DIR/build" --config Release -j"$(nproc)" \
    || { fail "Build fehlgeschlagen — Details in $LOG."; finish 3; }
ok "llama.cpp kompiliert: $LLAMA_DIR/build/bin/llama-server"

# ── 5. Modell herunterladen ──────────────────────────────────────────────────
if [ ! -f "$MODEL_PATH" ]; then
    say "Lade Modell $MODEL_NAME herunter (~${NEED_MB} MB) ..."
    run mkdir -p "$MODEL_DIR"
    run curl -fL -C - -o "$MODEL_PATH" "$MODEL_URL" \
        || { fail "Modell-Download fehlgeschlagen — Skript erneut ausführen, um fortzusetzen."; finish 3; }
    ok "Modell heruntergeladen: $MODEL_PATH"
fi

# ── 6. Start-Skript anlegen (KEIN Autostart-Eintrag) ────────────────────────
mkdir -p "$HOME/bin"
NGL_FLAG=""
[ "$BACKEND" != "cpu" ] && NGL_FLAG="-ngl 999"
cat > "$HOME/bin/ki-server.sh" <<EOF
#!/usr/bin/env bash
exec "$LLAMA_DIR/build/bin/llama-server" -m "$MODEL_PATH" --jinja $NGL_FLAG \\
    -c $CTX --host 127.0.0.1 --port 8080
EOF
chmod +x "$HOME/bin/ki-server.sh"
ok "Start-Skript angelegt: ~/bin/ki-server.sh (rein manuell — kein Autostart)."

# ── 7. Server einmalig starten & prüfen ──────────────────────────────────────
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

# ── 8. Zusammenfassung ───────────────────────────────────────────────────────
echo
say "══════════════════════════════════════════════════════════"
ok "Einrichtung abgeschlossen: $MODEL_NAME auf $BACKEND-Backend."
say "Horsti nutzt diesen Server automatisch (127.0.0.1:8080 ist bereits die"
say "Standard-Adresse). Falls du zwischenzeitlich auf Cloud (Groq/OpenRouter)"
say "umgestellt hattest: Einstellungen → Lokal → Speichern."
say "Zum späteren manuellen Starten: ~/bin/ki-server.sh (kein Autostart eingerichtet)."
say "══════════════════════════════════════════════════════════"
finish 0
