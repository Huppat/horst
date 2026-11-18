#!/usr/bin/env bash
# Horst Doppelklick-Installer für Arch/CachyOS bauen.
#
# Ergebnis ist EINE ausführbare Datei: das Qt6-Installerprogramm mit dem angehängten
# pacman-Paket. Der Nutzer doppelklickt sie, bestätigt "Ausführen", drückt "Installieren"
# und gibt sein Passwort ein — mehr nicht.
set -euo pipefail

# Neue Rust-Version laden (falls installiert)
if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
cd "$SCRIPT_DIR"

echo "==> Prüfe benötigte Werkzeuge..."
if ! command -v pacman >/dev/null 2>&1; then
    echo "FEHLER: Dieses Skript baut das Arch-Paket und läuft nur auf Arch/CachyOS." >&2
    echo "        Für Debian/Ubuntu stattdessen ./build-installer.sh benutzen." >&2
    exit 1
fi
if ! command -v cargo >/dev/null 2>&1; then
    echo "Cargo/Rust fehlt, installiere über rustup..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    . "$HOME/.cargo/env"
fi
for tool in node npm cmake g++; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "$tool fehlt, installiere über pacman (braucht sudo-Passwort)..."
        case "$tool" in
            node|npm) sudo pacman -S --needed --noconfirm nodejs npm ;;
            cmake)    sudo pacman -S --needed --noconfirm cmake ;;
            g++)      sudo pacman -S --needed --noconfirm gcc ;;
        esac
    fi
done
if [ ! -f /usr/lib/cmake/Qt6/Qt6Config.cmake ]; then
    echo "Qt6 fehlt, installiere über pacman (braucht sudo-Passwort)..."
    sudo pacman -S --needed --noconfirm qt6-base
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

echo "==> Baue Arch-Paket mit electron-builder..."
cd electron
rm -f dist/*.pacman
npx electron-builder --linux pacman
cd "$SCRIPT_DIR"

PKG_FILE="$(find electron/dist -maxdepth 1 -name "*${CARGO_VERSION}*.pacman" | head -n1)"
if [ -z "$PKG_FILE" ]; then
    echo "FEHLER: Kein Arch-Paket für Version ${CARGO_VERSION} in electron/dist gefunden." >&2
    exit 1
fi

echo "==> Baue Installer-Programm (Qt6)..."
cmake -S installer -B installer/build -DCMAKE_BUILD_TYPE=Release -DHORST_ARCH_INSTALLER=ON >/dev/null
cmake --build installer/build --parallel >/dev/null
STUB="installer/build/horst-installer-stub"

echo "==> Setze Installer und Paket zusammen..."
OUT="electron/dist/Horst-Installer-${CARGO_VERSION}"
rm -f "$OUT"
cat "$STUB" "$PKG_FILE" > "$OUT"

# 64-Byte-Footer anhängen: 8 Byte Magic, 8 Byte Paketgröße (little endian),
# 48 Byte Version. Muss zum Footer-Struct in installer/horst-installer.cpp passen.
PKG_SIZE="$(stat -c%s "$PKG_FILE")"
python3 - "$OUT" "$PKG_SIZE" "$CARGO_VERSION" <<'PYEOF'
import struct, sys
out, size, version = sys.argv[1], int(sys.argv[2]), sys.argv[3]
footer = b"HORSTPKG" + struct.pack("<Q", size) + version.encode("utf-8").ljust(48, b"\0")[:48]
assert len(footer) == 64, len(footer)
with open(out, "ab") as f:
    f.write(footer)
PYEOF

chmod +x "$OUT"

# Zusätzlich als tar.gz: Browser entfernen beim Herunterladen das Ausführbar-Bit,
# tar erhält es. Wer die Datei direkt kopiert bekommt, nimmt einfach die nackte Datei.
TARBALL="electron/dist/Horst-Installer-${CARGO_VERSION}.tar.gz"
rm -f "$TARBALL"
tar czf "$TARBALL" -C electron/dist "Horst-Installer-${CARGO_VERSION}"

echo
echo "==> Fertig:"
echo "    $SCRIPT_DIR/$OUT"
echo "      → doppelklicken, 'Ausführen' bestätigen, 'Installieren' drücken"
echo "    $SCRIPT_DIR/$TARBALL"
echo "      → für die Weitergabe per Download (erhält das Ausführbar-Bit)"
