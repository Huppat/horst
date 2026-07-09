#!/usr/bin/env bash
# ================================================
# start-claude-local.sh
# Startet: llama.cpp-Server → LiteLLM-Proxy → Claude Code
# Modell: Qwen3.6-1.7B-Q8_0.gguf
# ================================================

clear

# --- Pfade ---
LLAMA_DIR="$HOME/src/llama.test"
MODEL_PATH="/mnt/C42EA36B2EA354E8/temp/Qwen3.6-35B-A3B-MXFP4_MOE/Qwen3.6-35B-A3B-MXFP4_MOE.gguf"
LITELLM_CONFIG="$HOME/src/litellm-config.yaml"

# --- Projektordner auswählen ---
workingDir="$HOME/source/repos"

echo
echo -e "\033[33mWaehlen Sie das Projektverzeichnis aus (Enter = Standard):\033[0m"

if command -v zenity >/dev/null 2>&1; then
    selectedDir="$(zenity --file-selection --directory --title="Projektverzeichnis auswaehlen" --filename="$workingDir/" 2>/dev/null || true)"
    if [[ -n "$selectedDir" ]]; then
        workingDir="$selectedDir"
    fi
else
    echo -e "\033[33mOrdner-Dialog nicht verfuegbar - Terminal-Auswahl wird verwendet.\033[0m"
    read -r -p "Projektverzeichnis [$workingDir]: " inputDir
    if [[ -n "$inputDir" ]]; then
        workingDir="${inputDir/#\~/$HOME}"
    fi
fi

if [[ ! -d "$workingDir" ]]; then
    echo -e "\033[31mVerzeichnis existiert nicht: $workingDir\033[0m"
    read -r -p "Druecken Sie Enter zum Beenden"
    exit 1
fi

echo -e "\033[32mGewaehltes Verzeichnis: $workingDir\033[0m"

# --- llama-server prüfen ---
echo
echo -e "\033[33mPrüfe, ob llama-server schon läuft...\033[0m"
if ! pgrep -f "llama-server" >/dev/null 2>&1; then
    echo -e "\033[33mllama-server läuft nicht — wird gestartet...\033[0m"
    "$LLAMA_DIR/llama-server" -m "$MODEL_PATH"  --port 8080 \
  --host 0.0.0.0 \
  --poll 0 \
  --parallel 1 \
  --n-gpu-layers 999 \
  --n-cpu-moe  32 \
  --temperature 0.7 \
  --cache-type-k q8_0 \
  --cache-type-v q8_0 \
  --reasoning-format auto \
  --ctx-size 225280 \
  --batch-size 1024 \
  --image-min-tokens 1024 \
  --ubatch-size 1024 \
  --threads 8 \
  --threads-batch 16 \
  --flash-attn 1 \
  --jinja \
  --mlock \
  --no-mmap \
  --embeddings \
  --perf \
  --cache-ram 16384 &
    LLAMA_PID=$!
    sleep 3

    # Prüfen, ob llama-server noch läuft
    if ! kill -0 "$LLAMA_PID" 2>/dev/null; then
        echo -e "\033[31mllama-server ist nicht gestartet. Bitte Modellpfad prüfen.\033[0m"
        read -r -p "Druecken Sie Enter zum Beenden"
        exit 1
    fi
else
    echo -e "\033[32mllama-server läuft bereits. Wird nicht neu gestartet.\033[0m"
    LLAMA_PID=""
fi


# --- Claude Code starten ---
cd "$workingDir" || exit 1

echo
echo -e "\033[32mStarte Claude Code über LiteLLM → Qwen3.6 lokal...\033[0m"

export ANTHROPIC_BASE_URL="http://127.0.0.1:8080"
export ANTHROPIC_AUTH_TOKEN="sk-no-key-required"
export ANTHROPIC_API_KEY=""

claude --dangerously-skip-permissions

echo
echo -e "\033[36mClaude Code wurde beendet.\033[0m"

# --- Server stoppen ---
echo -e "\033[33mLiteLLM-Proxy wird gestoppt...\033[0m"
kill "$LITELLM_PID" 2>/dev/null
if [[ -n "$LLAMA_PID" ]]; then
    echo -e "\033[33mllama-server wird gestoppt...\033[0m"
    kill "$LLAMA_PID" 2>/dev/null
else
    echo -e "\033[36mllama-server war schon läuft — bleibt aktiv.\033[0m"
fi

read -r -p "Druecken Sie Enter zum Beenden"
