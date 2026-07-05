# Deterministisches LLM-Server-Installer-Skript — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ein autarkes Bash-Skript richtet den lokalen KI-Server (llama.cpp + passendes Modell) komplett ohne KI-Beteiligung ein — Hardware erkennen, kompilieren, Modell laden, einmalig starten — und wird künftig der empfohlene Erstweg im Willkommens-Dialog statt Groq/OpenRouter.

**Architecture:** Neues Modul `src/llm_server_setup.rs` (Muster: `src/nvidia.rs`) bettet das Skript `src/horsti_llm_server_setup.sh` per `include_str!` ein, schreibt es beim Start ins Datenverzeichnis und startet es sichtbar in einem Terminal. Die bestehende Terminal-Erkennungskette aus `nvidia.rs` wandert in ein gemeinsames Modul `src/terminal_launch.rs`. Der Welcome-Dialog löst das Skript über eine neue IPC-Nachricht aus, statt Cloud-Zugang anzubieten.

**Tech Stack:** Rust (Backend, Tokio), Bash (Setup-Skript), Electron/vanilla JS (Frontend).

## Global Constraints

- Keine Unit-Tests in diesem Projekt (Projekt-Konvention) — Verifikation über `cargo build --release`, `node --check`, `bash -n` (Syntaxprüfung) und Skript-Testläufe mit Trockenlauf-/Test-Schaltern (Muster aus `horsti_nvidia_setup.sh`).
- Version bei JEDER Codeänderung bumpen (in `Cargo.toml` und `electron/package.json`, synchron).
- Kein Commit ohne ausdrückliche Anweisung des Nutzers.
- Kein Autostart-Eintrag für den Server (explizite Nutzer-Vorgabe) — nur ein manuelles Startskript `~/bin/ki-server.sh`.
- Kontextfenster `-c 65536` (bzw. `-c 32768` als Fallback bei wenig Speicher) — verdoppelt gegenüber der alten Skill-Staffel.
- `--jinja` niemals weglassen (sonst keine Werkzeug-Aufrufe möglich).

---

### Task 1: Gemeinsame Terminal-Start-Hilfsfunktion auslagern

**Files:**
- Create: `src/terminal_launch.rs`
- Modify: `src/nvidia.rs:32-54` (`run_setup_in_terminal`)
- Modify: `src/main.rs` (Modul registrieren)

**Interfaces:**
- Produces: `pub fn run_script_in_terminal(script: &std::path::Path) -> Result<(), String>` — versucht eine feste Kette bekannter Terminal-Programme, gibt `Ok(())` beim ersten Erfolg zurück, sonst `Err(<Hinweistext>)`.

- [ ] **Step 1: `src/terminal_launch.rs` mit der ausgelagerten Logik anlegen**

```rust
//! Gemeinsame Hilfsfunktion: ein Bash-Skript sichtbar in einem Terminalfenster
//! starten. Wird von allen autarken (KI-freien) Setup-Skripten genutzt
//! (NVIDIA-Treiber-Setup, LLM-Server-Setup) — Versuchskette gängiger
//! Terminal-Programme, das erste vorhandene gewinnt.

use std::path::Path;
use std::process::Command;

pub fn run_script_in_terminal(script: &Path) -> Result<(), String> {
    let script = script.to_string_lossy();
    let attempts: &[(&str, Vec<String>)] = &[
        ("x-terminal-emulator", vec!["-e".into(), format!("bash {script}")]),
        ("gnome-terminal", vec!["--".into(), "bash".into(), script.to_string()]),
        ("mate-terminal", vec!["-e".into(), format!("bash {script}")]),
        ("xfce4-terminal", vec!["-e".into(), format!("bash {script}")]),
        ("konsole", vec!["-e".into(), "bash".into(), script.to_string()]),
    ];
    for (term, args) in attempts {
        if Command::new(term).args(args).spawn().is_ok() {
            return Ok(());
        }
    }
    Err(format!(
        "Kein Terminal-Programm gefunden. Bitte im Terminal von Hand ausführen: bash {script}"
    ))
}
```

- [ ] **Step 2: `src/nvidia.rs` auf die gemeinsame Funktion umstellen**

Ersetze in `src/nvidia.rs` die Funktion `run_setup_in_terminal` (Zeilen 32-54):

```rust
/// Startet das Setup-Skript sichtbar in einem Terminalfenster (sudo fragt dort nach
/// dem Passwort). Komplett ohne KI — übersteht damit auch das OpenRouter-Free-Limit.
pub fn run_setup_in_terminal() -> Result<(), String> {
    ensure_setup_script();
    crate::terminal_launch::run_script_in_terminal(&setup_script_path())
}
```

- [ ] **Step 3: Modul in `src/main.rs` registrieren**

In `src/main.rs`, bei den anderen `mod`-Deklarationen (dort, wo z. B. `mod nvidia;` steht) ergänzen:

```rust
mod terminal_launch;
```

- [ ] **Step 4: Build prüfen**

Run: `cargo build --release 2>&1 | tail -15`
Expected: `Finished` ohne Fehler oder Warnungen zu `nvidia.rs`/`terminal_launch.rs`.

- [ ] **Step 5: Commit**

```bash
git add src/terminal_launch.rs src/nvidia.rs src/main.rs
git commit -m "refactor: gemeinsame Terminal-Start-Hilfsfunktion auslagern"
```

---

### Task 2: Setup-Skript `src/horsti_llm_server_setup.sh` schreiben

**Files:**
- Create: `src/horsti_llm_server_setup.sh`

**Interfaces:**
- Consumes: nichts (eigenständiges Bash-Skript, keine Rust-Abhängigkeit außer `include_str!` in Task 3).
- Produces: bei Erfolg `~/llama.cpp/build/bin/llama-server`, ein Modell in `~/modelle/`, `~/bin/ki-server.sh`, und (im Nicht-Trockenlauf) einen laufenden Server auf `127.0.0.1:8080`.

- [ ] **Step 1: Skript-Datei anlegen**

```bash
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
```

- [ ] **Step 2: Syntax prüfen**

Run: `bash -n src/horsti_llm_server_setup.sh`
Expected: keine Ausgabe (Exit-Code 0).

- [ ] **Step 3: Trockenlauf für alle drei Hardware-Pfade testen**

```bash
chmod +x src/horsti_llm_server_setup.sh
HORSTI_LLMSETUP_TEST=cpu HORSTI_LLMSETUP_RAM_MB=4000 HORSTI_LLMSETUP_DRYRUN=1 ./src/horsti_llm_server_setup.sh
HORSTI_LLMSETUP_TEST=cuda HORSTI_LLMSETUP_VRAM_MB=24000 HORSTI_LLMSETUP_DRYRUN=1 ./src/horsti_llm_server_setup.sh
HORSTI_LLMSETUP_TEST=vulkan HORSTI_LLMSETUP_VRAM_MB=8000 HORSTI_LLMSETUP_DRYRUN=1 ./src/horsti_llm_server_setup.sh
```

Expected: Jeder Lauf wählt das erwartete Modell (Qwen3-4B/30B-A3B/8B) und die
erwartete `CTX` (32768/65536/65536), zeigt `[Trockenlauf]` vor `apt-get`/`cmake`-Aufrufen,
prüft die Modell-URL live (Netzverbindung vorausgesetzt) und bricht NICHT wegen
`set -u`-Fehlern ab. Bei jedem Lauf wird `~/bin/ki-server.sh` real angelegt (das ist
kein verändernder Systemeingriff) — Inhalt danach mit `cat ~/bin/ki-server.sh` prüfen:
enthält `--jinja`, die richtige `-c`-Zahl, und bei `cuda`/`vulkan` `-ngl 999`
(bei `cpu` nicht).

- [ ] **Step 4: Commit**

```bash
git add src/horsti_llm_server_setup.sh
git commit -m "feat: autarkes Installer-Skript fuer lokalen KI-Server"
```

---

### Task 3: Rust-Modul `src/llm_server_setup.rs`

**Files:**
- Create: `src/llm_server_setup.rs`
- Modify: `src/main.rs` (Modul registrieren + `ensure_setup_script()` beim Start aufrufen)

**Interfaces:**
- Consumes: `crate::terminal_launch::run_script_in_terminal` (Task 1), `crate::config::data_dir()`.
- Produces: `pub fn ensure_setup_script()`, `pub fn run_setup_in_terminal() -> Result<(), String>` — beide Signaturen identisch zum bestehenden `nvidia`-Modul, damit `ipc.rs` (Task 4) sie analog verwenden kann.

- [ ] **Step 1: Modul anlegen**

```rust
//! Startet das autarke LLM-Server-Setup-Skript (llama.cpp + Modell) — komplett
//! ohne KI-Beteiligung, übersteht damit jedes Cloud-Kontingent-Limit.

const SETUP_SCRIPT: &str = include_str!("horsti_llm_server_setup.sh");

fn setup_script_path() -> std::path::PathBuf {
    crate::config::data_dir().join("horsti_llm_server_setup.sh")
}

/// Schreibt das Setup-Skript bei jedem Start neu (damit Updates ankommen). Best effort.
pub fn ensure_setup_script() {
    let path = setup_script_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&path, SETUP_SCRIPT).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
}

/// Startet das Setup-Skript sichtbar in einem Terminalfenster (sudo fragt dort nach
/// dem Passwort). Komplett ohne KI — übersteht damit auch jedes Cloud-Limit.
pub fn run_setup_in_terminal() -> Result<(), String> {
    ensure_setup_script();
    crate::terminal_launch::run_script_in_terminal(&setup_script_path())
}
```

- [ ] **Step 2: Modul registrieren und Skript beim Start schreiben lassen**

In `src/main.rs`, neben `mod nvidia;` ergänzen:

```rust
mod llm_server_setup;
```

Und dort, wo `nvidia::ensure_setup_script();` (Zeile 56) aufgerufen wird, direkt danach ergänzen:

```rust
llm_server_setup::ensure_setup_script();
```

- [ ] **Step 3: Build prüfen**

Run: `cargo build --release 2>&1 | tail -15`
Expected: `Finished` ohne Fehler/Warnungen.

- [ ] **Step 4: Manuell verifizieren, dass das Skript korrekt geschrieben wird**

Run:
```bash
rm -f ~/.local/share/horst/horsti_llm_server_setup.sh
./target/release/horst &
sleep 1
kill %1
ls -l ~/.local/share/horst/horsti_llm_server_setup.sh
```
Expected: Datei existiert mit Rechten `-rwxr-xr-x` (0o755).

- [ ] **Step 5: Commit**

```bash
git add src/llm_server_setup.rs src/main.rs
git commit -m "feat: Rust-Modul zum Einbetten und Starten des LLM-Server-Setup-Skripts"
```

---

### Task 4: IPC-Anbindung — neue Nachricht `RunLocalServerSetup`

**Files:**
- Modify: `src/ipc.rs:44-75` (`ElectronMsg`), `src/ipc.rs:318-330` (Match-Arm neben `RunDriverSetup`)

**Interfaces:**
- Consumes: `crate::llm_server_setup::run_setup_in_terminal() -> Result<(), String>` (Task 3), `BackendMsg::Error { id, message }` (bereits vorhanden).
- Produces: neue `ElectronMsg`-Variante `RunLocalServerSetup`, die das Frontend (Task 5) senden kann.

- [ ] **Step 1: Neue Nachricht im Enum ergänzen**

In `src/ipc.rs`, in `enum ElectronMsg` direkt nach `RunDriverSetup,` (Zeile 73) ergänzen:

```rust
    /// Startet das autarke LLM-Server-Setup-Skript (llama.cpp + Modell) in einem
    /// sichtbaren Terminal — komplett ohne KI, übersteht jedes Cloud-Limit.
    RunLocalServerSetup,
```

- [ ] **Step 2: Handler ergänzen**

In `src/ipc.rs`, direkt nach dem `ElectronMsg::RunDriverSetup => { ... }`-Block (Zeilen 323-330) ergänzen:

```rust
            ElectronMsg::RunLocalServerSetup => {
                // Sichtbares Terminal mit dem autarken Setup-Skript — kein KI-Aufruf,
                // kein Cloud-Kontingent nötig.
                if let Err(e) = crate::llm_server_setup::run_setup_in_terminal() {
                    let _ = msg_tx
                        .send(BackendMsg::Error { id: "local-server-setup".to_string(), message: e })
                        .await;
                }
            }
```

- [ ] **Step 3: Build prüfen**

Run: `cargo build --release 2>&1 | tail -15`
Expected: `Finished` ohne Fehler.

- [ ] **Step 4: Commit**

```bash
git add src/ipc.rs
git commit -m "feat: IPC-Nachricht fuer autarken LLM-Server-Setup"
```

---

### Task 5: Frontend — Welcome-Dialog auf das Skript umstellen

**Files:**
- Modify: `electron/renderer/app.js:81-124` (`showWelcomeDialog`)

**Interfaces:**
- Consumes: sendet `{ type: 'run_local_server_setup' }` über `window.horst.send` (bestehender IPC-Kanal, keine neue Frontend-API nötig).

- [ ] **Step 1: Dialogtext und Button-Handler anpassen**

In `electron/renderer/app.js`, Funktion `showWelcomeDialog` (Zeilen 81-124) ersetzen:

```javascript
function showWelcomeDialog(serverFound) {
    const ov = document.createElement('div');
    ov.id = 'question-overlay';
    ov.innerHTML = `
        <div id="question-box" class="welcome-box">
            <div id="question-title">👋 Willkommen bei Horsti!</div>
            <div id="question-text">
                <p>Damit ich für dich arbeiten kann, brauche ich ein KI-Modell.</p>
                <p>Am besten läuft dafür ein <strong>lokaler KI-Server</strong>: kostenlos, ohne
                Limits, und deine Daten bleiben bei dir. Er muss nicht auf diesem Rechner
                laufen — ich kann auch einen KI-Server auf einem <strong>anderen Rechner in
                deinem Netzwerk</strong> nutzen (dessen Adresse trägst du einfach in den
                Einstellungen ein).</p>
                <p>Ich kann dir den Server auch <strong>automatisch einrichten</strong>: ein
                Skript erkennt deine Hardware, kompiliert llama.cpp und lädt ein passendes
                Modell herunter — komplett ohne KI-Kontingent, dauert aber 10-30 Minuten
                (öffnet sich in einem eigenen Fenster).</p>
                <p><strong>Hast du schon einen lokalen KI-Server</strong> (z.&nbsp;B. llama.cpp
                oder LM&nbsp;Studio) — hier oder im Netzwerk?</p>
            </div>
            <div id="question-buttons">
                <button id="welcome-yes">Ja, habe ich</button>
                <button id="welcome-no" class="primary">Nein — bitte automatisch einrichten</button>
            </div>
        </div>`;
    document.body.appendChild(ov);

    ov.querySelector('#welcome-yes').onclick = () => {
        ov.remove();
        if (serverFound) {
            addHorstBubble('Lokaler KI-Server gefunden (127.0.0.1:8080) — du bist startklar! 🎉');
        } else {
            // Server läuft woanders (Netzwerk) oder auf anderem Port: Adresse eintragen lassen.
            openSettingsPanel('local');
            showSaveStatus('Trag hier die Adresse deines KI-Servers ein und speichere.');
        }
    };
    ov.querySelector('#welcome-no').onclick = () => {
        ov.remove();
        window.horst.send({ type: 'run_local_server_setup' });
        addHorstBubble('Ein Terminalfenster öffnet sich und richtet den lokalen KI-Server ein (10-30 Minuten). Ich melde mich, sobald du fertig bist und die Adresse http://127.0.0.1:8080 in den Einstellungen (Reiter "Lokal") bereits als Standard eingetragen ist.');
    };
}
```

- [ ] **Step 2: Syntax prüfen**

Run: `node --check electron/renderer/app.js`
Expected: keine Ausgabe (Exit-Code 0).

- [ ] **Step 3: Manuell im Electron-Fenster testen**

```bash
rm -f ~/.local/share/horst/.welcome_shown ~/.local/share/horst/config.json
cd electron && npm start
```
Expected: Willkommens-Dialog erscheint mit dem neuen Text, Klick auf "Nein — bitte
automatisch einrichten" öffnet ein Terminalfenster mit dem Setup-Skript (Log-Kopf
"Horsti: Lokalen KI-Server einrichten" sichtbar) und im Chat erscheint die neue
Horst-Bubble. Danach Terminal schließen (Ctrl+C), kein Absturz des Electron-Fensters.

- [ ] **Step 4: Commit**

```bash
git add electron/renderer/app.js
git commit -m "feat: Welcome-Dialog bietet autarkes Setup-Skript als Erstweg an"
```

---

### Task 6: Skill-Text umschreiben — auf das Skript verweisen

**Files:**
- Modify: `src/skills.rs:44-118` (`DEFAULT_KI_SERVER`)

**Interfaces:**
- Consumes: nichts Neues — reiner Textinhalt, der bei fehlender Datei einmalig auf die Platte geschrieben wird (`ensure_default_skills`, unverändert).

- [ ] **Step 1: `DEFAULT_KI_SERVER`-Text ersetzen**

In `src/skills.rs` den kompletten Inhalt der Konstante `DEFAULT_KI_SERVER` (Zeilen 47-118) ersetzen durch:

```rust
const DEFAULT_KI_SERVER: &str = "\
# Anleitung: Lokalen KI-Server installieren (llama.cpp)

Horsti hat ein fertiges, autarkes Installer-Skript für den lokalen KI-Server —
KEINE eigenen Schritte mehr nötig. Nutze diese Anleitung nur, wenn der Nutzer
explizit danach fragt (z. B. \"richte mir einen lokalen KI-Server ein\") und der
Willkommens-Dialog nicht bereits das Skript angeboten hat.

## Ablauf
1. Sage dem Nutzer klar: das Skript erkennt Hardware (NVIDIA/AMD/CPU), kompiliert
   llama.cpp und lädt ein passendes Modell — dauert 10-30 Minuten, läuft in einem
   eigenen Terminalfenster, braucht KEIN KI-Kontingent.
2. Löse es NICHT selbst per run_shell aus — das Skript startet in einem
   sichtbaren Terminal (sudo fragt dort nach dem Passwort). Bitte den Nutzer
   stattdessen, im Einstellungs-Dialog auf den Einrichten-Knopf zu klicken, oder
   falls der Willkommens-Dialog schon vorbei ist: das Skript liegt unter
   ~/.local/share/horst/horsti_llm_server_setup.sh und kann direkt im Terminal
   mit `bash ~/.local/share/horst/horsti_llm_server_setup.sh` gestartet werden.
3. Nach Abschluss: die Adresse http://127.0.0.1:8080 ist bereits Horstis
   Standardeinstellung (Reiter \"Lokal\") — nur falls der Nutzer zwischenzeitlich
   auf Cloud (Groq/OpenRouter) umgestellt hatte, muss er im Reiter \"Lokal\" auf
   Speichern klicken.

Regeln:
- Das Skript NIE selbst mit run_shell im Hintergrund starten (es braucht ein
  sichtbares Terminal für die sudo-Passwortabfrage).
- Bei Problemen: den Nutzer auf das Protokoll ~/horsti-llm-server-setup.log
  verweisen, nicht selbst versuchen, den Build zu reparieren.
";
```

- [ ] **Step 2: Build prüfen**

Run: `cargo build --release 2>&1 | tail -15`
Expected: `Finished` ohne Fehler.

- [ ] **Step 3: Commit**

```bash
git add src/skills.rs
git commit -m "docs: KI-Server-Skill verweist auf autarkes Setup-Skript"
```

---

### Task 7: Version bumpen & Gesamtverifikation

**Files:**
- Modify: `Cargo.toml` (Version)
- Modify: `electron/package.json` (Version)

**Interfaces:**
- Keine neuen Schnittstellen — Abschluss-Task.

- [ ] **Step 1: Version synchron bumpen**

In `Cargo.toml`: `version = "0.1.88"`
In `electron/package.json`: `"version": "0.1.88",`

- [ ] **Step 2: Gesamten Build und alle Syntaxprüfungen laufen lassen**

```bash
cargo build --release 2>&1 | tail -15
node --check electron/renderer/app.js
bash -n src/horsti_llm_server_setup.sh
echo ALLES_OK
```
Expected: `Finished` für cargo, keine Ausgabe für die beiden anderen Prüfungen,
abschließend `ALLES_OK`.

- [ ] **Step 3: Commit**

```bash
git add Cargo.toml electron/package.json
git commit -m "chore: Version auf 0.1.88 (LLM-Server-Installer-Skript)"
```

---

## Verifikation vor Abschluss (manuell, außerhalb des Plans)

Diese Schritte kannst nur du auf deinem echten System durchführen (echte Hardware,
echte Downloads — nicht Teil der obigen Tasks, da kein Testsystem verfügbar ist):

1. `.welcome_shown`/`config.json` löschen, Electron-App starten, Willkommens-Dialog
   mit "Nein" bestätigen → Terminal öffnet sich, Skript läuft real durch (nicht
   nur Trockenlauf) auf deiner Hardware.
2. Prüfen, ob am Ende `curl http://127.0.0.1:8080/v1/models` den Modellnamen
   liefert und Horsti (ohne Cloud-Umstellung) diesen Server sofort nutzt.
3. System neu starten, prüfen dass der Server NICHT automatisch wieder läuft
   (kein Autostart) — `~/bin/ki-server.sh` von Hand ausführen, um ihn erneut zu
   starten.
