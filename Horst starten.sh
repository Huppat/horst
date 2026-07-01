#!/usr/bin/env bash
# Horst starten — Rust-Backend + Electron-Frontend in einem Schritt.
# Dieses Skript findet den Horst-Projektordner relativ zu seinem eigenen Speicherort
# und kann daher in jeden beliebigen Ordner verschoben werden.

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
HORST_DIR="$(cd "$SCRIPT_DIR/../projekte/horst" 2>/dev/null && pwd)"

# Fallback: Skript liegt direkt neben dem Projektordner
if [ -z "$HORST_DIR" ] || [ ! -f "$HORST_DIR/target/release/horst" ]; then
    HORST_DIR="$(cd "$SCRIPT_DIR/horst" 2>/dev/null && pwd)"
fi

# Letzter Fallback: fester Pfad
if [ -z "$HORST_DIR" ] || [ ! -f "$HORST_DIR/target/release/horst" ]; then
    HORST_DIR="$HOME/projekte/horst"
fi

BACKEND="$HORST_DIR/target/release/horst"
ELECTRON="$HORST_DIR/electron/node_modules/.bin/electron"
FRONTEND="$HORST_DIR/electron"

if [ ! -f "$BACKEND" ]; then
    zenity --error --text="Horst-Binary nicht gefunden:\n$BACKEND" 2>/dev/null \
        || echo "FEHLER: Horst-Binary nicht gefunden: $BACKEND" >&2
    exit 1
fi

# Backend starten (im Hintergrund, Workspace = Home)
"$BACKEND" --workspace "$HOME" &
BACKEND_PID=$!

# Electron starten (blockiert bis Fenster geschlossen)
"$ELECTRON" "$FRONTEND"

# Fenster zu → Backend beenden
kill "$BACKEND_PID" 2>/dev/null
wait "$BACKEND_PID" 2>/dev/null
