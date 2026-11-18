#!/usr/bin/env bash
# Horst Doppelklick-Installer für Ubuntu/Debian bauen.
#
# Ergebnis ist EINE ausführbare Datei, aufgebaut in Blöcken:
#   [Eintritt-Programm (C), 1 Megabyte] [Vorab-Skript, 64 KiB] [Qt-Installerprogramm] [.deb] [64 Byte Fußzeile]
# Der Nutzer doppelklickt sie, bestätigt "Ausführen", drückt "Installieren" und gibt sein
# Passwort ein — mehr nicht. Der Eintritt-Block am Dateianfang ist der Grund, warum überhaupt
# etwas passiert: er macht die Datei zu einem Programm, das der Desktop ausführt, statt sie
# einem Texteditor zu geben (Einzelheiten unten, beim Bau dieses Blocks).
#
# Gebaut wird auf Ubuntu/Debian: dpkg-deb, cargo, node, g++ und git werden gebraucht. Für
# Arch/CachyOS gibt es ein eigenes Skript (./build-installer-arch.sh) mit eigener
# Installer-Quelle — dieses Skript hier ist Ubuntu.
set -euo pipefail

# Neue Rust-Version laden (falls installiert)
if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
cd "$SCRIPT_DIR"

echo "==> Prüfe benötigte Werkzeuge..."
# Dieses Skript ist das Ubuntu-/Debian-Bau-Skript: es baut das .deb, und fehlende Werkzeuge
# werden über apt nachgezogen. Für Arch/CachyOS gibt es ./build-installer-arch.sh.
if ! command -v apt >/dev/null 2>&1 || ! command -v dpkg >/dev/null 2>&1; then
    echo "FEHLER: Dieser Rechner hat kein apt/dpkg. ./build-installer.sh ist das Ubuntu-Bau-Skript." >&2
    echo "        Für Arch/CachyOS stattdessen ./build-installer-arch.sh benutzen." >&2
    exit 1
fi
# "$1" Werkzeug, "$2" Paketname auf Ubuntu/Debian
nachziehen() {
    echo "$1 fehlt, installiere über apt (braucht sudo-Passwort)..."
    sudo apt-get install -y "$2"
}

# dpkg-deb baut das .deb — ohne dieses Werkzeug gibt electron-builder kein Debian-Paket her,
# gleich auf welchem Rechner gebaut wird.
if ! command -v dpkg-deb >/dev/null 2>&1; then
    echo "FEHLER: dpkg-deb fehlt — ohne dieses Werkzeug entsteht kein .deb." >&2
    echo "        sudo apt-get install -y dpkg-dev" >&2
    exit 1
fi
if ! command -v cargo >/dev/null 2>&1; then
    echo "Cargo/Rust fehlt, installiere über rustup..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    . "$HOME/.cargo/env"
fi
if ! command -v node >/dev/null 2>&1; then
    nachziehen node nodejs
fi
# npm wird nur gebraucht, wenn der Builder nicht schon im Projekt liegt. Liegt er dort — was
# nach dem ersten npm install der Fall ist — wird er direkt aufgerufen: ohne npm, ohne Netz,
# ohne Wurzelrechte.
# Damit der Builder auch ohne npm das .deb richtig zusammenbaut, steht in electron/package.json
# die Zeile "packageManager": "traversal". Grund: electron-builder ermittelt den Abhängigkeitsbaum
# seiner node_modules sonst durch "npm list" und bricht auf einem Rechner ohne npm mit
# "spawn npm ENOENT" ab (auf diesem Rechner passiert genau das: node 24 vorhanden, npm nicht
# installiert). "traversal" ist electron-builders eigener Ersatz dafür — er liest den Baum direkt
# aus node_modules heraus, ohne npm und ohne Netz. Nachgewiesen: das fertige Paket enthält
# ./opt/Horst/resources/app.asar mit complete node_modules/ws (19 Einträge) und ./opt/Horst/horsti.
# In der JSON-Datei selbst ist kein Kommentar möglich, deshalb steht der Grund hier.
BUILDER="$SCRIPT_DIR/electron/node_modules/.bin/electron-builder"
if [ ! -x "$BUILDER" ]; then
    echo "electron-builder liegt nicht in electron/node_modules — es wird npm gebraucht."
    nachziehen npm npm
    BUILDER=""
fi
for tool in cmake g++ cc file; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        case "$tool" in
            cmake) nachziehen cmake cmake ;;
            # file wird unten zur Nachprüfung gebraucht: der Desktop entscheidet nach dem
            # Dateityp, ob er die Datei ausführt oder in einen Editor legt.
            file)  nachziehen file file ;;
            # build-essential bringt g++, make und die C-Header — der Quellbau von llama.cpp
            # (Einrichtungsroutine auf dem Zielrechner) und das Eintritt-Programm des
            # Installers (unten, mit cc gebaut) brauchen genau das.
            g++)   nachziehen g++ build-essential ;;
            cc)    nachziehen cc  build-essential ;;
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
# Der Builder liegt im Projekt — aufgerufen wird er von hier, npm ist dann nicht nötig.
if [ -n "$BUILDER" ]; then
    "$BUILDER" --linux deb
else
    npx electron-builder --linux deb
fi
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
# Die heruntergeladenen .deb bleiben liegen — der nächste Bau braucht sie wieder und muss
# nicht noch einmal ins Netz.
QT64_LADE_ORDNER="${QT64}-deb"
QT64_LISTE="$QT64_LADE_ORDNER/Packages.txt"

# Was für diesen Bau gebraucht wird: die Entwicklungs-Pakete (Header, libQt6*.so, moc, rcc)
# und die Laufzeit-Pakete daneben — die .so-Verweise der Entwicklungs-Pakete zeigen auf die
# Bibliotheken der Laufzeit-Pakete, und ohne die kann der Verlinker nicht nachsehen. ICU hängt
# an Qt6Core, OpenGL an Qt6Gui. libpcre2 und libzstd gehören dazu, weil moc und rcc selbst
# diese Bibliotheken brauchen: ohne sie ist die moc-Zeile der erste Fehler auf einem Rechner,
# der Qt nicht installiert hat.
QT64_PAKETE=(
    qt6-base-dev qt6-base-dev-tools
    libqt6core6t64 libqt6gui6t64 libqt6widgets6t64 libqt6network6t64
    libqt6dbus6t64 libqt6opengl6t64
    libicu74 libgl1 libglx0 libopengl0
    libpcre2-16-0 libpcre2-8-0 libzstd1
)

qt64_pruefen() {   # 0 = Ausrüstung vollständig
    QT64_FEHLEND=""
    for pfad in "$QT64_WERKZEUGE/moc" "$QT64_WERKZEUGE/rcc" \
                "$QT64_BIBLIOTHEK/libQt6Core.so" "$QT64_BIBLIOTHEK/libQt6Gui.so" \
                "$QT64_BIBLIOTHEK/libQt6Widgets.so" "$QT64_BIBLIOTHEK/libQt6Network.so" \
                "$QT64_EINBINDUNG/QtCore/QVariant" "$QT64_EINBINDUNG/QtWidgets/QApplication"; do
        [ -e "$pfad" ] || QT64_FEHLEND="$QT64_FEHLEND\n    $pfad"
    done
    [ -z "$QT64_FEHLEND" ]
}

# "$1" Paketname → Pfad in der Verteiler-Liste, leer wenn die Liste ihn nicht hergibt
qt64_deb_pfad() {
    awk -v paket="$1" '
        BEGIN { RS = "" }
        {
            name = ""; pfad = "";
            n = split($0, zeile, "\n");
            for (i = 1; i <= n; i++) {
                if (zeile[i] ~ /^Package: /)       name = substr(zeile[i], 10);
                else if (zeile[i] ~ /^Filename: /) pfad = substr(zeile[i], 11);
            }
            if (name == paket && pfad != "") { print pfad; exit }
        }' "$QT64_LISTE"
}

qt64_ausruestung_beschaffen() {
    mkdir -p "$QT64" "$QT64_LADE_ORDNER" || return 1
    if [ ! -s "$QT64_LISTE" ]; then
        echo "    hole die Paketliste von Ubuntu 24.04 (noble)..."
        : >"$QT64_LISTE"
        for zweig in main universe; do
            if ! curl -fsS --retry 3 \
                 "http://archive.ubuntu.com/ubuntu/dists/noble/$zweig/binary-amd64/Packages.gz" \
                 | gzip -dc >>"$QT64_LISTE"; then
                rm -f "$QT64_LISTE"
                echo "FEHLER: die Ubuntu-Paketliste ist nicht zu holen (kein Internet?)." >&2
                echo "        Sonst hilft Handarbeit: die .deb von" >&2
                echo "        http://archive.ubuntu.com/ubuntu/pool/universe/q/qt6-base/ holen und" >&2
                echo "        mit dpkg-deb -x nach $QT64 auspacken." >&2
                return 1
            fi
        done
    fi
    for paket in "${QT64_PAKETE[@]}"; do
        pfad="$(qt64_deb_pfad "$paket")"
        if [ -z "$pfad" ]; then
            echo "FEHLER: $paket kommt in der Ubuntu-24.04-Liste nicht vor." >&2
            return 1
        fi
        deb="$QT64_LADE_ORDNER/${pfad##*/}"
        if [ ! -s "$deb" ]; then
            echo "    hole $paket..."
            if ! curl -fsS --retry 3 -o "$deb" "http://archive.ubuntu.com/ubuntu/$pfad"; then
                rm -f "$deb"
                echo "FEHLER: $paket konnte nicht heruntergeladen werden." >&2
                return 1
            fi
        fi
        echo "    packe ${pfad##*/} aus"
        if ! dpkg-deb -x "$deb" "$QT64"; then
            echo "FEHLER: $deb ließ sich nicht auspacken." >&2
            return 1
        fi
    done
    return 0
}

if ! qt64_pruefen; then
    echo "==> Qt-6.4-Bau-Ausrüstung fehlt in $QT64 — wird selbst beschafft"
    printf "%b\n" "$QT64_FEHLEND"
    qt64_ausruestung_beschaffen || exit 1
    if ! qt64_pruefen; then
        echo "FEHLER: die Qt-6.4-Bau-Ausrüstung in $QT64 bleibt unvollständig, es fehlt:" >&2
        printf "%b\n" "$QT64_FEHLEND" >&2
        echo "  Nötige Ubuntu-24.04-Pakete: ${QT64_PAKETE[*]}" >&2
        echo "  Von Hand: dpkg-deb -x <paket>.deb $QT64" >&2
        exit 1
    fi
fi

BAU_ORDNER="installer/build"
STUB="$BAU_ORDNER/horst-installer-stub"
rm -rf "$BAU_ORDNER"; mkdir -p "$BAU_ORDNER"
# moc und rcc sind die Werkzeuge DIESER Qt-Fassung — nicht die der hiesigen. LD_LIBRARY_PATH
# zeigt ihnen die Bibliotheken derselben Fassung: auf einem Rechner ohne Qt würde moc sonst
# seine Bibliothek gar nicht finden, und auf einem Rechner mit neuerer Qt-Fassung würde er die
# neuere erwischen.
LD_LIBRARY_PATH="$QT64_BIBLIOTHEK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
    "$QT64_WERKZEUGE/moc" installer/horst-installer.cpp -I"$QT64_EINBINDUNG/QtCore" -o "$BAU_ORDNER/horst-installer.moc"
# --no-compress: rccs Standardverfahren (zstd) zieht das Symbol qt_resourceFeatureZstd in die
# Datei, und das gibt es erst in neueren Qt-Reihen — mit ihm wäre der Installer auf 6.4 nicht
# ladbar. Der Anhang ist ein einziges Icon, die Komprimierung bringt hier nichts.
LD_LIBRARY_PATH="$QT64_BIBLIOTHEK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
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

echo "==> Baue Eintritt-Programm (nur C-Bibliothek, kein Qt)..."
# Warum dieses Programm überhaupt existiert: die Installer-Datei fing mit dem Vorab-Skript an,
# der Desktop las "application/x-shellscript" und bot Texteditor oder Terminal-Fenster an statt
# zu installieren. Nachgewiesen auf einem Ubuntu-Desktop:
#     file --mime-type  ->  text/x-shellscript
#     gio info          ->  standard::content-type: application/x-shellscript
# Mit einem ELF-Programm am Dateianfang sieht der Desktop "application/x-executable" und
# führt die Datei aus. Dieses Programm braucht keine Qt-Bibliothek — es muss also auch auf
# einem Rechner anlaufen können, auf dem noch gar nichts installiert ist.
# Feste Blocklängen. Sie müssen zu installer/horst-installer-eintritt.c passen (dort heißen
# dieselben Zahlen EINTRITT und VORAB_LAENGE): der Eintritt-Block wird auf 1 MiB aufgefüllt,
# die Vorab-Stufe beginnt genau dahinter, der Qt-Stub genau hinter der Vorab-Stufe.
EINTRITT_ANFANG=1048576
EINTRITT_QUELLE="installer/horst-installer-eintritt.c"
EINTRITT="$BAU_ORDNER/horst-eintritt"
cc -O2 -Wall -Wextra -o "$EINTRITT" "$EINTRITT_QUELLE"
EINTRITT_GROESSE="$(stat -c%s "$EINTRITT")"
# Der Eintritt-Block hat eine feste Länge; das Vorab-Skript beginnt danach. Passt das
# Programm nicht hinein, verschieben sich alle Blöcke und nichts findet mehr zusammen.
if [ "$EINTRITT_GROESSE" -gt "$EINTRITT_ANFANG" ]; then
    echo "FEHLER: $EINTRITT ist ${EINTRITT_GROESSE} Byte — weiter als den Eintrittblock ${EINTRITT_ANFANG}." >&2
    echo "        Ort der Vorab-Stufe verschiebt sich; EINTRITT_ANFANG in diesem Skript und" >&2
    echo "        EINTRITT in $EINTRITT_QUELLE anheben." >&2
    exit 1
fi

echo "==> Setze Eintritt-Programm, Vorab-Skript, Installer und Paket zusammen..."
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
# [Eintritt-Programm, aufgefüllt auf EINTRITT_ANFANG][Vorab-Skript, aufgefüllt auf EINBAUSTELLE]
# [Qt-Stub][Paket][Fußzeile]
cat "$EINTRITT" > "$OUT"
head -c $(( EINTRITT_ANFANG - EINTRITT_GROESSE )) /dev/zero >> "$OUT"
cat "$VORAB" >> "$OUT"
head -c "$AUFFUELLUNG" /dev/zero | tr '\0' '#' >> "$OUT"
cat "$STUB" "$PKG_FILE" >> "$OUT"

# 64-Byte-Footer anhängen: 8 Byte Magic, 8 Byte Paketgröße (little endian),
# 48 Byte Version. Muss zum Footer-Struct in installer/horst-installer.cpp passen.
# Das .deb erkennt das Programm selbst — es beginnt mit "!<arch>" — und wird über apt
# eingespielt. Für Arch/CachyOS gibt es einen eigenen Bau: ./build-installer-arch.sh mit der
# eingefrorenen Quelle installer/horst-installer-arch.cpp.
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

# Nachprüfung: was der Desktop beim Doppelklick tut, hängt am erkannten Dateityp. Steht am
# Dateianfang ein Shell-Skript, lautet der Typ "text/x-shellscript" und die Datei landet im
# Texteditor (genau das war der alte Fehler). Steht dort ein ELF-Programm, lautet er
# "application/x-executable" bzw. "application/x-pie-executable" und die Datei wird ausgeführt.
# Nautilus fragt denselben Wert über gio ab, also wird beider Antwort geprüft. Am
# Eintritt-Programm selbst gemessen: file → application/x-pie-executable, gio →
# application/x-executable, gio-Symbol → application-x-executable.
DATEI_TYP="$(file -b --mime-type "$OUT")"
case "$DATEI_TYP" in
    application/x-executable | application/x-pie-executable) ;;
    *)
        echo "FEHLER: file stuft $OUT als '$DATEI_TYP' ein, nicht als ausführbares Programm." >&2
        echo "        Ein Doppelklick öffnet damit ein Anzeigeprogramm statt zu installieren." >&2
        echo "        Der Eintritt-Block steht nicht am Dateianfang — siehe Zusammensetzung oben." >&2
        exit 1 ;;
esac
if command -v gio >/dev/null 2>&1; then
    GIO_TYP="$(gio info "$OUT" 2>/dev/null | grep -m1 'standard::content-type' | sed 's/.*: //')"
    case "$GIO_TYP" in
        application/x-executable | application/x-pie-executable) ;;
        *)
            echo "FEHLER: gio stuft $OUT als '$GIO_TYP' ein — der Doppelklick wird kein Programm starten." >&2
            exit 1 ;;
    esac
    # Das Symbol ist das Entscheidende: danach richtet der Dateimanager, ob er "Ausführen"
    # anbietet oder die Datei in ein Anzeigeprogramm legt.
    GIO_SYMBOL="$(gio info "$OUT" 2>/dev/null | grep -m1 'standard::icon' | sed 's/.*: //')"
    case "$GIO_SYMBOL" in
        *application-x-executable*) ;;
        *) echo "WARNUNG: gio nennt das Symbol '$GIO_SYMBOL' — nicht das eines ausführbaren Programms." >&2 ;;
    esac
    echo "    Dateityp: file → $DATEI_TYP, gio → $GIO_TYP, Symbol → $GIO_SYMBOL (Doppelklick führt aus)"
else
    echo "    Dateityp: file → $DATEI_TYP (gio auf diesem Rechner nicht vorhanden, nicht mitgeprüft)"
fi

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
