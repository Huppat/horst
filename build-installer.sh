#!/usr/bin/env bash
# Horst Doppelklick-Installer für Debian/Ubuntu bauen.
#
# Ergebnis ist EINE ausführbare Datei: das Qt6-Installerprogramm mit dem angehängten
# .deb-Paket. Der Nutzer doppelklickt sie, bestätigt "Ausführen", drückt "Installieren"
# und gibt sein Passwort ein — mehr nicht. Dasselbe Verfahren wie ./build-installer-arch.sh
# für Arch/CachyOS, nur mit dem Debian-Paket dahinter.
#
# Das Ergebnis läuft auf Debian/Ubuntu. Gebaut werden kann es überall, wo dpkg-deb, cargo,
# node, cmake, g++ und Qt6 da sind — also auch auf dieser Arch-/CachyOS-Maschine.
set -euo pipefail

# Neue Rust-Version laden (falls installiert)
if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
cd "$SCRIPT_DIR"

echo "==> Prüfe benötigte Werkzeuge..."
# Gebaut wird das Debian-Paket, aber die Bau-Maschine muss keine Debian-Maschine sein —
# auf Arch/CachyOS vorbauen ist ausdrücklich vorgesehen. Fehlende Werkzeuge zieht deshalb
# der Paketverwalter DIESES Rechners nach, nicht der des Zielsystems.
if command -v pacman >/dev/null 2>&1; then
    BAU_VERWALTER=pacman
elif command -v apt >/dev/null 2>&1 && command -v dpkg >/dev/null 2>&1; then
    BAU_VERWALTER=apt
else
    BAU_VERWALTER=""
fi
# "$1" Werkzeug, "$2" Paketname auf Debian/Ubuntu, "$3" Paketname auf Arch/CachyOS
nachziehen() {
    if [ -z "$BAU_VERWALTER" ]; then
        echo "FEHLER: $1 fehlt, und dieser Rechner hat keinen bekannten Paketverwalter" >&2
        echo "        (weder pacman noch apt). Bitte von Hand nachinstallieren." >&2
        exit 1
    fi
    if [ "$BAU_VERWALTER" = pacman ]; then
        echo "$1 fehlt, installiere über pacman (braucht sudo-Passwort)..."
        sudo pacman -S --needed --noconfirm "$3"
    else
        echo "$1 fehlt, installiere über apt (braucht sudo-Passwort)..."
        sudo apt install -y "$2"
    fi
}

# dpkg-deb baut das .deb — ohne dieses Werkzeug gibt electron-builder kein Debian-Paket her,
# gleich auf welchem Rechner gebaut wird.
if ! command -v dpkg-deb >/dev/null 2>&1; then
    echo "FEHLER: dpkg-deb fehlt — ohne dieses Werkzeug entsteht kein .deb." >&2
    echo "        Debian/Ubuntu: sudo apt install -y dpkg · Arch/CachyOS: sudo pacman -S dpkg" >&2
    exit 1
fi
if ! command -v cargo >/dev/null 2>&1; then
    echo "Cargo/Rust fehlt, installiere über rustup..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    . "$HOME/.cargo/env"
fi
if ! command -v node >/dev/null 2>&1 || ! command -v npm >/dev/null 2>&1; then
    nachziehen node nodejs nodejs
fi
for tool in cmake g++; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        case "$tool" in
            cmake) nachziehen cmake cmake cmake ;;
            g++)   nachziehen g++ build-essential gcc ;;
        esac
    fi
done
# Qt wird HIER nicht mehr über den Paketverwalter des Bau-Rechners geholt: der Installer muss
# gegen Qt 6.4 gebaut sein, nicht gegen die Fassung dieses Rechners. Die dafür nötige
# Bau-Ausrüstung wird weiter unten geprüft (Abschnitt "Installer-Programm").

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
npx electron-builder --linux deb
cd "$SCRIPT_DIR"

# Gezielt das Paket DIESER Version nehmen — in dist/ können ältere Builds liegen,
# und eine blinde Suche erwischt sonst ein beliebiges (real passiert mit 0.1.48).
PKG_FILE="$(find electron/dist -maxdepth 1 -name "*_${CARGO_VERSION}_*.deb" | head -n1)"
if [ -z "$PKG_FILE" ]; then
    echo "FEHLER: Kein .deb für Version ${CARGO_VERSION} in electron/dist gefunden." >&2
    exit 1
fi

echo "==> Baue Installer-Programm (Qt 6.4)... das Vorab-Skript wird nicht gebaut, nur vorangestellt"
# Der Installer muss auch auf Ubuntu 24.04 laufen, und das bringt Qt 6.4 mit. Ein Installer,
# der gegen die neuere Qt-Fassung DIESES Rechners gebaut ist, verlangt Symbole, die auf 6.4
# gar nicht existieren — dort weist ihn der Lader ab, gleich welches Versions-Kennzeichen man
# hinterher in die Datei schreibt. Darum wird gegen eine festgelegte Qt-6.4-Bau-Ausrüstung
# gebaut: die Debian-Pakete von Ubuntu 24.04, einmalig heruntergeladen und ausgepackt.
# Ort: ~/.cache/horst-qt6.4.2  (HORST_QT64_DIR setzt einen anderen Ort)
QT64="${HORST_QT64_DIR:-$HOME/.cache/horst-qt6.4.2}"
QT64_EINBINDUNG="$QT64/usr/include/x86_64-linux-gnu/qt6"
QT64_BIBLIOTHEK="$QT64/usr/lib/x86_64-linux-gnu"
QT64_WERKZEUGE="$QT64/usr/lib/qt6/libexec"
QT64_FEHLEND=""
for pfad in "$QT64_WERKZEUGE/moc" "$QT64_WERKZEUGE/rcc" \
            "$QT64_BIBLIOTHEK/libQt6Core.so" "$QT64_BIBLIOTHEK/libQt6Gui.so" \
            "$QT64_BIBLIOTHEK/libQt6Widgets.so" "$QT64_BIBLIOTHEK/libQt6Network.so" \
            "$QT64_EINBINDUNG/QtCore/QVariant" "$QT64_EINBINDUNG/QtWidgets/QApplication"; do
    [ -e "$pfad" ] || QT64_FEHLEND="$QT64_FEHLEND\n    $pfad"
done
if [ -n "$QT64_FEHLEND" ]; then
    echo "FEHLER: die Qt-6.4-Bau-Ausrüstung in $QT64 ist unvollständig, es fehlt:" >&2
    printf "%b\n" "$QT64_FEHLEND" >&2
    echo "  Diese sechs Ubuntu-24.04-Pakete gehören ausgepackt dort hinein (je ein Ordner," >&2
    echo "  dann die entpackten Ordner usr/ nach $QT64/ zusammenfügen):" >&2
    echo "    qt6-base-dev, qt6-base-dev-tools," >&2
    echo "    libqt6core6, libqt6gui6, libqt6widgets6, libqt6network6" >&2
    echo "  Auf dieser Maschine liegt das heruntergeladene Paket unter /tmp/ubuntu24-qt/." >&2
    exit 1
fi

BAU_ORDNER="installer/build"
STUB="$BAU_ORDNER/horst-installer-stub"
rm -rf "$BAU_ORDNER"; mkdir -p "$BAU_ORDNER"
# moc und rcc sind die Werkzeuge DIESER Qt-Fassung — nicht die der hiesigen.
"$QT64_WERKZEUGE/moc" installer/horst-installer.cpp -I"$QT64_EINBINDUNG/QtCore" -o "$BAU_ORDNER/horst-installer.moc"
# --no-compress: rccs Standardverfahren (zstd) zieht das Symbol qt_resourceFeatureZstd in die
# Datei, und das gibt es erst in neueren Qt-Reihen — mit ihm wäre der Installer auf 6.4 nicht
# ladbar. Der Anhang ist ein einziges Icon, die Komprimierung bringt hier nichts.
"$QT64_WERKZEUGE/rcc" --no-compress installer/resources.qrc -o "$BAU_ORDNER/qrc_resources.cpp"
# -I auf die Wurzel UND die Modul-Ordner: die Qt-Kopfzeilen schreiben <QtWidgets/qapplication.h>,
# der Quelltext aber <QApplication> — beides wird gebraucht.
# horst-installer.moc wird vom Quelltext selbst eingeschlossen (Zeile am Dateiende) und darf
# nicht zusätzlich als Übersetzungseinheit angegeben werden.
# --allow-shlib-undefined und -rpath-link: die Debian-Bibliotheken verweisen auf Symbole fremder
# Pakete (ICU), die hier nicht Teil der Ausrüstung sind — beim Verlinken ansehen, aber nicht
# anlasten. Es entsteht kein eingetragener Laufzeitpfad, der Installer sucht also auf dem
# Zielrechner die dortigen Qt-Bibliotheken.
g++ -std=c++17 -O2 -fPIC \
    -I"$QT64_EINBINDUNG" -I"$QT64_EINBINDUNG/QtCore" -I"$QT64_EINBINDUNG/QtGui" \
    -I"$QT64_EINBINDUNG/QtWidgets" -I"$QT64_EINBINDUNG/QtNetwork" -I"$QT64_EINBINDUNG/QtOpenGL" \
    -I"$BAU_ORDNER" \
    -o "$STUB" installer/horst-installer.cpp "$BAU_ORDNER/qrc_resources.cpp" \
    -L"$QT64_BIBLIOTHEK" -Wl,-rpath-link="$QT64_BIBLIOTHEK" -Wl,--allow-shlib-undefined \
    -lQt6Widgets -lQt6Network -lQt6Gui -lQt6Core

# Nachprüfung: der Stub darf nur den Knoten Qt_6.4 verlangen (und das allgemeine Qt_6). Ein
# höherer Knoten heißt, es wurde gegen eine neuere Fassung gebaut — dann läuft der Installer
# auf Ubuntu 24.04 nicht, und das ist genau der Fehler, den dieser Bauvorgang vermeiden soll.
QT_KNOTEN="$(readelf -V "$STUB" | grep -oE 'Name: Qt_6(\.[0-9]+)?' | awk '{print $2}' | sort -V | tail -n1)"
if [ "$QT_KNOTEN" != "Qt_6.4" ]; then
    echo "FEHLER: der Installer verlangt Qt-Versionsknoten '$QT_KNOTEN' statt Qt_6.4." >&2
    echo "        Er wurde nicht gegen die Qt-6.4-Ausrüstung gebaut — siehe oben." >&2
    exit 1
fi
echo "    Qt-Versionsbedarf: $QT_KNOTEN (läuft auf Qt 6.4 und jeder neueren Fassung)"

echo "==> Setze Vorab-Skript, Installer und Paket zusammen..."
# Das Vorab-Skript wird auf eine feste Länge aufgefüllt, damit der Qt-Stub immer an derselben
# Stelle beginnt — das Vorab-Skript verlässt sich auf genau diese Zahl (EINBAUSTELLE).
VORAB="installer/horst-installer-vorab.sh"
EINBAUSTELLE=65536
VORAB_GROESSE="$(stat -c%s "$VORAB")"
if [ "$VORAB_GROESSE" -gt "$EINBAUSTELLE" ]; then
    echo "FEHLER: $VORAB ist ${VORAB_GROESSE} Byte lang — weiter als die Einbaustelle ${EINBAUSTELLE}." >&2
    echo "        Bitte EINBAUSTELLE in $VORAB und in diesem Skript anheben." >&2
    exit 1
fi
AUFFUELLUNG=$(( EINBAUSTELLE - VORAB_GROESSE ))

OUT="electron/dist/Horst-Installer-${CARGO_VERSION}"
rm -f "$OUT"
cat "$VORAB" > "$OUT"
head -c "$AUFFUELLUNG" /dev/zero | tr '\0' '#' >> "$OUT"
cat "$STUB" "$PKG_FILE" >> "$OUT"

# 64-Byte-Footer anhängen: 8 Byte Magic, 8 Byte Paketgröße (little endian),
# 48 Byte Version. Muss zum Footer-Struct in installer/horst-installer.cpp passen.
# Das .deb erkennt das Programm selbst — es beginnt mit "!<arch>" — und ruft dann apt
# statt pacman. Darum ist der Zusammenbau auf beiden Verteilern derselbe Vorgang.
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
echo "    $SCRIPT_DIR/$PKG_FILE"
echo "      → das nackte .deb, für die Installation über den Paketverwalter"
echo
echo "    Diese Dateien gehören auf einen Debian-/Ubuntu-Rechner — hier sind sie nur"
echo "    vorbereitet. Für ein Arch-/CachyOS-Paket ./build-installer-arch.sh benutzen."
