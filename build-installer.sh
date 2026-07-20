#!/usr/bin/env bash
# Horst .deb-Installer für Debian/Ubuntu bauen — Rust-Backend + Electron-Frontend
# in ein Paket. Für Arch/CachyOS gibt es das eigenständige ./build-installer-arch.sh.
set -euo pipefail

# Neue Rust-Version laden (falls installiert)
if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
cd "$SCRIPT_DIR"

echo "==> Prüfe benötigte Werkzeuge..."
if ! command -v cargo >/dev/null 2>&1; then
    echo "Cargo/Rust fehlt, installiere über rustup..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    . "$HOME/.cargo/env"
fi
if ! command -v node >/dev/null 2>&1 || ! command -v npm >/dev/null 2>&1; then
    echo "Node/npm fehlt, installiere über apt (braucht sudo-Passwort)..."
    sudo apt install -y nodejs npm
fi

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
# Alte Pakete vorher wegräumen — liegen mehrere .deb im Ordner, ist beim
# Installieren ein Klick auf die falsche Datei vorprogrammiert (real passiert).
rm -f dist/*.deb
npm run dist

# Gezielt das Paket DIESER Version nehmen — in dist/ können ältere Builds liegen,
# und eine blinde Suche erwischt sonst ein beliebiges (real passiert mit 0.1.48).
DEB_FILE="$(find dist -maxdepth 1 -name "*_${CARGO_VERSION}_*.deb" | head -n1)"
if [ -z "$DEB_FILE" ]; then
    echo "FEHLER: Kein .deb für Version ${CARGO_VERSION} in electron/dist gefunden." >&2
    exit 1
fi

echo "==> Fertig: $SCRIPT_DIR/electron/$DEB_FILE"
echo "    Installieren mit: sudo dpkg -i \"$SCRIPT_DIR/electron/$DEB_FILE\""
echo
echo "    (Für Arch/CachyOS stattdessen ./build-installer-arch.sh benutzen —"
echo "     das erzeugt den Doppelklick-Installer.)"
