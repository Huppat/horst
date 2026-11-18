#!/usr/bin/env bash
#
# Vorab-Stufe des Horst-Doppelklick-Installers — läuft vor dem Qt-Fenster.
#
# Grund: auf einem frisch installierten Ubuntu ist Qt6 nicht unbedingt da. Ein Qt-Programm,
# dem seine Bibliothek fehlt, bricht ab, bevor es irgendetwas melden kann. Diese Stufe zieht
# deshalb nach, was das Fenster braucht, und startet das eigentliche Programm erst danach.
#
# Sie richtet in dieser Reihenfolge:
#   1. Fußzeile am Dateiende lesen — sie sagt, wie groß das angehängte Paket ist
#   2. auf Pakete prüfen (nicht auf einzelne Bibliotheksdateien), fehlende nachinstallieren
#   3. Qt-Stub und Paket in eine Datei im Cache schreiben
#   4. diese Datei starten
#
# Alles kommt in den Cache, nichts nach /tmp: /tmp ist ein tmpfs, liegt also im Speicher.
# Ein Installer von gut 170 Megabyte gehört auf die Platte.
#
# Passwort: genau einmal, mit sudo -v. Danach läuft der ganze Installer mit sudo -n.
# pkexec gibt es hier nicht mehr, und pacman ist auf Ubuntu kein Programm.
#
# Datei-Aufbau: [Eintritt-Programm, 1 MiB] [Vorab-Skript, 64 KiB] [Qt-Stub] [Paket] [64 Byte Fußzeile]
# Fußzeile = "HORSTPKG", 8 Byte Paketgröße little-endian, 48 Byte Fassung.
#
# Der Eintritt-Programm-Block (installer/horst-installer-eintritt.c) am Dateianfang ist nötig,
# damit der Desktop die Datei überhaupt als ausführbar einstuft — finge die Datei mit diesem
# Skript an, wäre ihr Typ "text/x-shellscript" und ein Doppelklick öffnete einen Texteditor.
# Dieses Skript läuft deshalb nicht mehr direkt aus der Installer-Datei heraus, sondern aus
# einer Kopie im Cache. Der Eintritt-Block hinterlässt im Umfeld, wo die Originaldatei liegt
# (HORST_QUELLDATEI) und wo darin der Qt-Stub anfängt (HORST_ANFANG).
#
# Nur prüfen, nichts installieren:  ./Horst-Installer-... --vorab-nur-pruefen

set -u

NUR_PRUEFEN=0
for argument in "$@"; do
    [ "$argument" = "--vorab-nur-pruefen" ] && NUR_PRUEFEN=1
done

CACHE="${XDG_CACHE_HOME:-$HOME/.cache}"
mkdir -p "$CACHE" 2>/dev/null || CACHE="/var/tmp"
PROTOKOLL="$CACHE/horst-installer-vorab.log"

meldung() { printf '%s\n' "$1"; printf '%s\n' "$1" >>"$PROTOKOLL" 2>/dev/null || true; }

# Ein Fehler ist beim Doppelklick nirgends zu lesen: es gibt kein Terminal, das die Zeile
# zeigt. Deshalb kommt der gesammelte Fehlertext am Ende zusätzlich auf den Bildschirm, wenn
# einer da ist und zenity vorhanden ist (zenity gehört zur Grundinstallation des Ubuntu-Desktops).
FEHLER_TEXT=""
fehler_dialog_zeigen() {
    [ -n "$FEHLER_TEXT" ] || return 0
    [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && return 0
    command -v zenity >/dev/null 2>&1 || return 0
    zenity --error --no-wrap --text="$FEHLER_TEXT" 2>/dev/null || true
}
trap fehler_dialog_zeigen EXIT

fehler()  {
    printf '%s\n' "$1" >&2
    printf '%s\n' "$1" >>"$PROTOKOLL" 2>/dev/null || true
    if [ -z "$FEHLER_TEXT" ]; then FEHLER_TEXT=$1; else FEHLER_TEXT="$FEHLER_TEXT
$1"; fi
}

# Der Eintritt-Block (ein kleines C-Programm am Dateianfang) schreibt dieses Skript in den
# Cache und startet es von dort. Aus dem Cache heraus ist dieses Skript aber nicht die
# Installer-Datei: Qt-Stub und Paket stecken nur in der Originaldatei. Der Eintritt-Block
# hinterlässt ihren Pfad im Umfeld; ohne ihn (Skript direkt aufgerufen) ist dieses Skript
# selbst die Quelle.
SELBST="${HORST_QUELLDATEI:-}"
[ -f "$SELBST" ] || SELBST="$(readlink -f "$0")"
GESAMT="$(stat -c%s "$SELBST")"
if [ "$GESAMT" -lt 64 ]; then
    fehler "FEHLER: Diese Datei ist zu klein für einen Horst-Installer."
    exit 1
fi

# ── 1. Fußzeile ───────────────────────────────────────────────────────────────
if [ "$(tail -c 64 "$SELBST" | head -c 8)" != "HORSTPKG" ]; then
    fehler "FEHLER: In dieser Datei ist kein Horst-Paket (die Fußzeile fehlt)."
    exit 1
fi
FASSUNG="$(tail -c 48 "$SELBST" | tr -d '\0')"

read -r -a GROESSEN <<< "$(tail -c 56 "$SELBST" | head -c 8 | od -An -v -tu1 | tr -s ' ' ' ' | sed 's/^ *//' | tr -d '\n')"
if [ "${#GROESSEN[@]}" -ne 8 ]; then
    fehler "FEHLER: Die Paketgröße in der Fußzeile kann nicht gelesen werden."
    exit 1
fi
PAKETGROESSE=0
i=7
while [ $i -ge 0 ]; do
    PAKETGROESSE=$(( PAKETGROESSE * 256 + GROESSEN[i] ))
    i=$(( i - 1 ))
done

PAKET_ANFANG=$(( GESAMT - 64 - PAKETGROESSE ))
if [ "$PAKET_ANFANG" -le 0 ]; then
    fehler "FEHLER: Die Größen in der Fußzeile passen nicht zur Datei."
    exit 1
fi

# Der Qt-Stub liegt immer an derselben Stelle: direkt hinter dem aufgefüllten Vorab-Block.
# Von diesem Skript aus ist die Installer-Datei aber nicht mehr die eigene Datei (es läuft aus
# dem Cache), also sagt der Eintritt-Block, wo der Stub in der Originaldatei anfängt. Ohne
# diesen Hinweis — dieses Skript wurde direkt aufgerufen, oder ein Installer einer älteren
# Bauart hat noch keinen Eintritt-Block — gilt die frühere Stelle 65536.
EINBAUSTELLE="${HORST_ANFANG:-65536}"
case "$EINBAUSTELLE" in
    '' | *[!0-9]*)
        fehler "FEHLER: Die angegebene Einbaustelle '$EINBAUSTELLE' ist keine Zahl."
        exit 1 ;;
esac
if [ "$EINBAUSTELLE" -ge "$PAKET_ANFANG" ]; then
    fehler "FEHLER: Diese Datei ist zu kurz für ein vollständig aufgefülltes Vorab-Skript."
    exit 1
fi
if [ "$(tail -c +$(( EINBAUSTELLE + 1 )) "$SELBST" | head -c 4 | od -An -v -tx1 | tr -d ' \n')" != "7f454c46" ]; then
    fehler "FEHLER: An der Einbaustelle $EINBAUSTELLE steht kein Programm."
    exit 1
fi
ANFANG=$EINBAUSTELLE
NEUSTART="$CACHE/horst-installer-${FASSUNG:-aktuell}"

# ── 2. Pakete ─────────────────────────────────────────────────────────────────
# Geprüft wird auf Pakete, nicht auf einzelne Bibliotheksdateien. Die Namen sind über die
# Ubuntu-Fassungen verschieden: seit 24.04 trägt das Qt-Paket das Anhängsel "t64", neuere
# Fassungen lassen es weg. Pro Gruppe wird das erste genommen, das dpkg kennt.
QT_MINDEST=6.4

PRUEF_PAKETE=(
    "libqt6widgets6t64 libqt6widgets6"   # zieht libqt6core6 und libqt6gui6 mit
    "libqt6network6t64 libqt6network6"
    "libglx0"
    "libopengl0"
    "libxcb-cursor0"
)

# dpkg-query antwortet leer und mit Rückgabe 1, wenn es das Paket nicht kennt.
dpkg_fassung() { dpkg-query -W -f='${Version}' "$1" 2>/dev/null; }

fassung_hoch_genug() {   # $1 = Fassungsstring, z.B. "6.4.2-0ubuntu0.24.04.1" oder "1:6.4.2-0ubuntu1"
    # dpkg kann der Fassung eine Epoche voranstellen ("1:"). Die darf nicht als Zahl gelesen
    # werden — genommen wird, was nach dem letzten Doppelpunkt kommt.
    zahl="$(printf '%s' "${1##*:}" | grep -oE '^[0-9]+(\.[0-9]+)?' | head -n1)"
    [ -n "$zahl" ] || return 1
    [ "$(printf '%s\n%s\n' "$QT_MINDEST" "$zahl" | sort -V | head -n1)" = "$QT_MINDEST" ]
}

FEHLEND=()
for zeile in "${PRUEF_PAKETE[@]}"; do
    da=0
    for name in $zeile; do
        fassung="$(dpkg_fassung "$name")"
        [ -n "$fassung" ] || continue
        case "$name" in
            libqt6*) fassung_hoch_genug "$fassung" || continue ;;
        esac
        da=1
        break
    done
    [ $da -eq 1 ] && continue
    FEHLEND+=("$zeile")
done

# sudo kann ohne Terminal nicht nach dem Passwort fragen, und ein Doppelklick aus dem
# Dateiverwalter bringt genau das mit: kein Terminal. Dann wird die eigene Datei in einem
# Terminal-Fenster noch einmal gestartet — dort läuft danach dasselbe Verfahren. Der Marker
# im Umfeld verhindert, dass das zweimal passiert.
selbst_im_terminal_starten() {   # Rückgabe 0 = ein Terminal-Fenster hat übernommen
    [ "${HORST_VORAB_TERMINAL:-}" = 1 ] && return 1
    [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && return 1
    local fenster
    for fenster in x-terminal-emulator gnome-terminal konsole xfce4-terminal mate-terminal kitty alacritty xterm; do
        command -v "$fenster" >/dev/null 2>&1 || continue
        meldung "Kein Terminal — der Installer fragt nach dem Passwort in einem Terminal-Fenster ($fenster)."
        if HORST_VORAB_TERMINAL=1 "$fenster" -e "$SELBST" "$@" 2>/dev/null; then return 0; fi
        if HORST_VORAB_TERMINAL=1 "$fenster" -- "$SELBST" "$@" 2>/dev/null; then return 0; fi
    done
    return 1
}

root_freischalten() {   # genau einmal nach dem Passwort, danach gilt der sudo-Zeitstempel
    sudo -n true 2>/dev/null && return 0
    if [ -t 0 ]; then
        meldung "Passwort für die Paketinstallation (gilt für den ganzen Installer):"
        sudo -v
        return $?
    fi
    # Kein Terminal, aber ein Bildschirm — genau das ist der Fall beim Doppelklick. Gefragt
    # wird mit dem üblichen Passwort-Fenster; das Passwort geht in sudo -S und wird nicht
    # behalten. Das Installer-Fenster später fragt nicht noch einmal — dann gilt der Zeitstempel.
    if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && command -v zenity >/dev/null 2>&1; then
        pw="$(zenity --password --title "Passwort für die Installation" 2>/dev/null)" || return 1
        [ -n "$pw" ] || return 1
        printf '%s\n' "$pw" | sudo -S -v 2>/dev/null
        ruck=$?
        pw=""
        return $ruck
    fi
    return 1
}

if [ "${#FEHLEND[@]}" -gt 0 ]; then
    if ! command -v apt-get >/dev/null 2>&1; then
        fehler "FEHLER: Dieses System hat kein apt-get. Der Horst-Installer ist für Ubuntu/Debian."
        exit 1
    fi
    LISTE=""
    for zeile in "${FEHLEND[@]}"; do LISTE="$LISTE ${zeile%% *},"; done
    meldung "Es fehlen:${LISTE%,} — werden über apt nachinstalliert."
    if ! root_freischalten; then
        if selbst_im_terminal_starten "$@"; then exit 0; fi
        fehler "FEHLER: Diese Pakete brauchen ein Passwort, aber dieses Skript läuft ohne Terminal — und es ist kein Terminal-Fenster zu finden."
        fehler "BITTE: im Terminal starten — cd \"$(dirname "$SELBST")\" && ./\"${SELBST##*/}\""
        exit 1
    fi

    for zeile in "${FEHLEND[@]}"; do
        geschafft=0
        for name in $zeile; do
            [ -n "$(dpkg_fassung "$name")" ] && { geschafft=1; break; }
            meldung "   apt-get install $name"
            if sudo -n apt-get install -y "$name"; then geschafft=1; break; fi
        done
        if [ $geschafft -eq 0 ]; then
            # Auf einem System mit langer nicht erneuerter Liste findet apt nichts.
            meldung "   Kein Paket gefunden — Paketliste erneuern, dann noch einmal."
            sudo -n apt-get update
            for name in $zeile; do
                if sudo -n apt-get install -y "$name"; then geschafft=1; break; fi
            done
        fi
        if [ $geschafft -eq 0 ]; then
            fehler "FEHLER: keines dieser Pakete ließ sich installieren: $zeile"
            exit 1
        fi
    done
fi

# Die Fassung des Pakets aus einer Gruppe, das auf diesem Rechner wirklich installiert
# ist. dpkg-query nennt auch ein der Datenbank bekanntes, aber nicht installiertes Paket —
# dann ist die Fassung leer. Leer heißt hier also „nicht installiert".
fassung_von() {   # $@ = Paketnamen derselben Gruppe
    local name fassung
    for name in "$@"; do
        fassung=$(dpkg_fassung "$name")
        if [ -n "$fassung" ]; then
            printf '%s (%s)\n' "$name" "$fassung"
            return 0
        fi
    done
    printf 'fehlt\n'
}

if [ $NUR_PRUEFEN -eq 1 ]; then
    meldung "Aufbau: $GESAMT Byte gesamt, Vorab-Skript $EINBAUSTELLE Byte, Qt-Stub $(( PAKET_ANFANG - EINBAUSTELLE )) Byte, Paket $PAKETGROESSE Byte, Fußzeile 64 Byte."
    meldung "Qt: $(fassung_von libqt6widgets6t64 libqt6widgets6)"
    meldung "OpenGL: $(fassung_von libglx0) / $(fassung_von libopengl0)"
    meldung "Neustart-Datei wäre: $NEUSTART"
    exit 0
fi

# ── 3. Qt-Stub und Paket in den Cache ─────────────────────────────────────────
# Jede Fassung hinterlässt hier eine Datei von der Größe des Pakets (gut 170 Megabyte).
# Die älteren werden weggeräumt, sonst wächst der Cache mit jedem Installer.
# Dazu die Kopie der Vorab-Stufe, die der Eintritt-Block abgelegt hat: sie liegt im Cache,
# aber nicht unbedingt in demselben Ordner, den dieses Skript hier CACHE nennt.
VORAB_ORDNER="$(dirname "$0")"
for alt in "$CACHE"/horst-installer-* "$CACHE"/horst-vorab-* "$VORAB_ORDNER"/horst-vorab-*; do
    [ "$alt" = "$NEUSTART" ] && continue
    [ "$alt" = "$0" ] && continue   # die eigene Datei: die ist gerade in Benutzung
    [ -f "$alt" ] || continue
    rm -f "$alt" 2>/dev/null || true
done

tail -c +"$(( ANFANG + 1 ))" "$SELBST" >"$NEUSTART" 2>/dev/null
if [ ! -s "$NEUSTART" ]; then
    fehler "FEHLER: $NEUSTART konnte nicht geschrieben werden. Ist die Platte voll?"
    exit 1
fi
chmod +x "$NEUSTART"

# ── 4. Fenster starten ────────────────────────────────────────────────────────
meldung "Installer-Fenster wird gestartet: $NEUSTART"
# Der Stub ist gegen Qt 6.4 gebaut. Qt meldet sonst eine Unstimmigkeit, wenn die laufende
# Bibliothek älter ist als die Bau-Fassung — auf Ubuntu 24.04 ist sie genau dieselbe.
export QT_DISABLE_VERSION_CHECK=1

exec "$NEUSTART" "$@"
