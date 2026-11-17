#!/usr/bin/env bash
# Horst-Installer: Vorab-Stufe — läuft, BEVOR das Qt-Fenster gestartet wird.
#
# Grund: der eigentliche Installer (horst-installer-stub) IST ein Qt-Programm. Auf einem
# frischen System ist Qt6 dort nicht installiert; dann bricht der Bibliotheks-Lader des
# Kernels ab, BEVOR das Qt-Programm die fehlende Bibliothek selbst nachinstallieren könnte.
# Zurück bleibt: doppelklicken, und es passiert gar nichts.
#
# Diese Stufe braucht nichts vom System außer shell, coreutils und dem Paketverwalter.
# Sie richtet in dieser Reihenfolge her:
#
#   1. Fußzeile am Dateiende lesen: sie sagt, wie groß das angehängte Paket ist
#   2. prüfen, welche Bibliotheken für das Qt-Fenster fehlen
#   3. fehlende über den Paketverwalter DIESES Systems nachziehen (pkexec oder sudo)
#   4. Qt-Stub mitsamt Paket und Fußzeile in eine Temp-Datei ausschreiben
#   5. diese Temp-Datei starten — sie ist genau der bisherige Installer, unverändert
#
# Aufbau der Datei: [dieses Skript][Qt-Stub][Paket][Fußzeile]
# Fußzeile = 64 Byte: "HORSTPKG", 8 Byte Paketgröße little-endian, 48 Byte Version.
#
# Prüfmodus: --vorab-nur-pruefen meldet den Aufbau und bleibt stehen, ohne zu starten.

set -u

NUR_PRUEFEN=0
for argument in "$@"; do
    [ "$argument" = "--vorab-nur-pruefen" ] && NUR_PRUEFEN=1
done

PROTOKOLL="${XDG_CACHE_HOME:-/tmp}/horst-installer-vorab.log"

meldung() {
    printf '%s\n' "$1"
    printf '%s\n' "$1" >>"$PROTOKOLL" 2>/dev/null || true
}
fehler() { printf '%s\n' "$1" >&2; printf '%s\n' "$1" >>"$PROTOKOLL" 2>/dev/null || true; }

SELBST="$(readlink -f "$0")"
GESAMT="$(stat -c%s "$SELBST")"
if [ "$GESAMT" -lt 64 ]; then
    fehler "FEHLER: die Datei ist zu klein für einen Horst-Installer."
    exit 1
fi

# Fußzeile: Magic, Paketgröße (little-endian), Version. Muss zum Footer-Struct in
# installer/horst-installer.cpp passen.
MAGIC="$(tail -c 64 "$SELBST" | head -c 8)"
if [ "$MAGIC" != "HORSTPKG" ]; then
    fehler "FEHLER: kein angehängtes Paket gefunden (Fußzeile fehlt)."
    exit 1
fi
VERSION="$(tail -c 48 "$SELBST" | tr -d '\0')"

read -r -a GROESSEN <<< "$(tail -c 56 "$SELBST" | head -c 8 | od -An -v -tu1 | tr -s ' ' ' ' | sed 's/^ *//' | tr -d '\n')"
if [ "${#GROESSEN[@]}" -ne 8 ]; then
    fehler "FEHLER: die Paketgröße in der Fußzeile kann nicht gelesen werden."
    exit 1
fi
PAKETGROESSE=0
i=7
while [ $i -ge 0 ]; do
    PAKETGROESSE=$(( PAKETGROESSE * 256 + GROESSEN[i] ))
    i=$(( i - 1 ))
done

# Das angehängte Paket beginnt hier; davor sitzt der Qt-Stub, davor dieses Skript.
PAKET_ANFANG=$(( GESAMT - 64 - PAKETGROESSE ))
if [ "$PAKET_ANFANG" -le 0 ]; then
    fehler "FEHLER: die Größen in der Fußzeile passen nicht zur Datei."
    exit 1
fi

# Dieses Skript ist beim Zusammenbau auf eine feste Länge aufgefüllt worden, der Qt-Stub
# beginnt deshalb immer an derselben Stelle. So muss die Temp-Datei nicht gesucht werden.
EINBAUSTELLE=65536
if [ "$EINBAUSTELLE" -ge "$PAKET_ANFANG" ]; then
    fehler "FEHLER: diese Datei ist zu kurz für ein vollständig aufgefülltes Vorab-Skript."
    exit 1
fi
STUB_KOPF="$(tail -c +$(( EINBAUSTELLE + 1 )) "$SELBST" | head -c 4 | od -An -tx1 | tr -d ' \n')"
if [ "$STUB_KOPF" != "7f454c46" ]; then
    fehler "FEHLER: an der Einbaustelle $EINBAUSTELLE beginnt kein Programm (ELF-Kopf fehlt)."
    exit 1
fi
ANFANG=$EINBAUSTELLE
NEUSTART="${XDG_CACHE_HOME:-/tmp}/horst-installer-neustart-${VERSION:-ohne-version}"

meldung "Horst-Installer ${VERSION:-"(Version unbekannt)"} — prüfe die Grundlagen für das Fenster…"

# Bibliotheken, ohne die das Qt-Fenster nicht hochkommt.
BENOETIGTE_BIBS=(
    libQt6Core.so.6
    libQt6Gui.so.6
    libQt6Widgets.so.6
    libQt6Network.so.6
    libGLX.so.0
    libOpenGL.so.0
    libxcb-cursor.so.0
)
SUCHORTE=( /usr/lib/x86_64-linux-gnu /usr/lib/x86_64-linux-gnu/qt6 /usr/lib64 /usr/lib )

bibliothek_da() {
    for ort in "${SUCHORTE[@]}"; do
        [ -r "$ort/$1" ] && return 0
    done
    return 1
}

# Der Verteiler dieses Systems, anhand dessen, was dort vorhanden ist.
if command -v apt-get >/dev/null 2>&1; then VERTEILER=apt
elif command -v pacman >/dev/null 2>&1; then VERTEILER=pacman
else VERTEILER=""; fi

# Rechte: direkt (als root), pkexec (Grafik-Abfrage — funktioniert auch per Doppelklick
# ohne Terminal) oder sudo.
if [ "$(id -u)" = 0 ]; then
    mit_rechten() { "$@"; }
elif command -v pkexec >/dev/null 2>&1; then
    mit_rechten() { pkexec "$@"; }
elif command -v sudo >/dev/null 2>&1; then
    mit_rechten() { sudo -n "$@"; }
else
    mit_rechten() { return 126; }
fi

FEHLEND=()
for bib in "${BENOETIGTE_BIBS[@]}"; do
    bibliothek_da "$bib" && continue
    case "$bib" in
        libQt6*)   gruppe=qt6 ;;
        libGLX*|libOpenGL*) gruppe=glvnd ;;
        libxcb-cursor*) gruppe=xcb-cursor ;;
        *) continue ;;
    esac
    schon=0
    for g in "${FEHLEND[@]:-}"; do [ "$g" = "$gruppe" ] && schon=1 && break; done
    [ $schon -eq 0 ] && FEHLEND+=("$gruppe")
done

if [ "${#FEHLEND[@]}" -eq 0 ]; then
    meldung "Alle Bibliotheken für das Installer-Fenster sind da."
else
    if [ -z "$VERTEILER" ]; then
        fehler "FEHLER: dieser Rechner hat keinen bekannten Paketverwalter (weder apt noch pacman). Bitte Qt6 von Hand installieren und den Installer erneut starten."
        exit 1
    fi
    LISTE=""; for g in "${FEHLEND[@]}"; do LISTE="$LISTE $g,"; done
    meldung "Für das Installer-Fenster fehlen:${LISTE%,}. Diese Programme werden jetzt über den Paketverwalter dieses Systems nachinstalliert — dafür wird das Passwort dieses Rechners gefragt."
    for gruppe in "${FEHLEND[@]}"; do
        case "$VERTEILER:$gruppe" in
            apt:qt6)         pakete=(libqt6widgets6t64 libqt6widgets6) ;;
            apt:glvnd)       pakete=(libglvnd0) ;;
            apt:xcb-cursor)  pakete=(libxcb-cursor0) ;;
            pacman:qt6)      pakete=(qt6-base) ;;
            pacman:glvnd)    pakete=(libglvnd) ;;
            pacman:xcb-cursor) pakete=(libxcb-cursor) ;;
            *) continue ;;
        esac
        geschafft=0
        for paket in "${pakete[@]}"; do
            meldung "   installiere: $paket"
            if [ "$VERTEILER" = apt ]; then befehl=(apt-get install -y "$paket"); else befehl=(pacman -S --needed --noconfirm "$paket"); fi
            if mit_rechten "${befehl[@]}"; then geschafft=1; break; fi
            if [ "$VERTEILER" = apt ]; then
                # Auf einer lange nicht aktualisierten Installation schlägt jeder Abriss fehl.
                meldung "   Misserfolg — die Paketlisten dieses Systems werden erneuert, dann erneut…"
                mit_rechten apt-get update
                if mit_rechten apt-get install -y "$paket"; then geschafft=1; break; fi
            fi
        done
        if [ $geschafft -eq 0 ]; then
            fehler "FEHLER: eine fehlende Bibliothek konnte nicht nachinstalliert werden."
            exit 1
        fi
    done
    immer_noch=0
    for bib in "${BENOETIGTE_BIBS[@]}"; do
        bibliothek_da "$bib" && continue
        fehler "FEHLER: $bib ist weiterhin nicht zu finden."
        immer_noch=$(( immer_noch + 1 ))
    done
    if [ $immer_noch -gt 0 ]; then
        fehler "Der Installer kann sein Fenster nicht öffnen. Bitte die Meldung oben lesen und Qt6 auf diesem System installieren."
        exit 1
    fi
    meldung "Alle benötigten Bibliotheken sind jetzt da."
fi

if [ $NUR_PRUEFEN -eq 1 ]; then
    STUBGROESSE=$(( PAKET_ANFANG - EINBAUSTELLE ))
    meldung "Aufbau dieser Datei: $GESAMT Byte gesamt, Vorab-Skript $EINBAUSTELLE Byte, Qt-Stub $STUBGROESSE Byte, Paket $PAKETGROESSE Byte, Fußzeile 64 Byte."
    meldung "Neustart-Datei wäre: $NEUSTART"
    exit 0
fi

tail -c +"$(( ANFANG + 1 ))" "$SELBST" >"$NEUSTART" 2>/dev/null
if [ ! -s "$NEUSTART" ]; then
    fehler "FEHLER: $NEUSTART konnte nicht angelegt werden."
    exit 1
fi
chmod +x "$NEUSTART"

meldung "Installer-Fenster wird gestartet: $NEUSTART"
# Qt prüft sonst selbst, ob die Bibliothek zur gebauten Fassung passt, und meldet bei einer
# älteren Bibliothek einen Unstimmigkeitsfehler. Genau das ist hier gewollt.
export QT_DISABLE_VERSION_CHECK=1
exec "$NEUSTART" "$@"
