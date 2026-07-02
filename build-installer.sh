#!/usr/bin/env bash
# Horst .deb-Installer bauen — Rust-Backend + Electron-Frontend in ein Paket.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
cd "$SCRIPT_DIR"

echo "==> Baue Rust-Backend (Release)..."
cargo build --release

echo "==> Prüfe Versionsgleichheit von Cargo.toml und electron/package.json..."
CARGO_VERSION="$(grep -m1 '^version' Cargo.toml | sed -E 's/version = "(.*)"/\1/')"
ELECTRON_VERSION="$(node -e "console.log(require('./electron/package.json').version)")"

if [ "$CARGO_VERSION" != "$ELECTRON_VERSION" ]; then
    echo "FEHLER: Versionsmismatch — Cargo.toml=$CARGO_VERSION, electron/package.json=$ELECTRON_VERSION" >&2
    echo "Bitte beide Versionsnummern synchronisieren, bevor der Installer gebaut wird." >&2
    exit 1
fi
echo "Version: $CARGO_VERSION"

echo "==> Baue .deb-Paket mit electron-builder..."
cd electron
npm run dist

DEB_FILE="$(find dist -maxdepth 1 -name '*.deb' | head -n1)"
if [ -z "$DEB_FILE" ]; then
    echo "FEHLER: Keine .deb-Datei in electron/dist gefunden." >&2
    exit 1
fi

echo "==> Fertig: $SCRIPT_DIR/electron/$DEB_FILE"
