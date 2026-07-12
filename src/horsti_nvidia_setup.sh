#!/usr/bin/env bash
# Horsti: NVIDIA-Treiber + CUDA (nvcc) automatisch einrichten — komplett ohne KI.
#
# Läuft als normaler Benutzer und ruft sudo gezielt auf (Passwortabfrage im Terminal).
# Unterstützt Karten ab der GTX-700er-Reihe (Kepler) aufwärts; ältere Karten werden
# mit klarer Warnung abgelehnt (keine lokale KI sinnvoll möglich).
# Idempotent: nach dem Neustart erneut ausführen → verifiziert nur und meldet OK.
#
# Test-Schalter (nur für Entwicklung):
#   HORSTI_SETUP_TEST=alt|kepler|modern   erzwingt einen Erkennungs-Pfad
#   HORSTI_SETUP_DRYRUN=1                 druckt install-Befehle statt sie auszuführen
#
# Exit-Codes: 0 = ok/nichts zu tun · 2 = GPU zu alt · 3 = Fehler

set -u
LOG="$HOME/horsti-nvidia-setup.log"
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
    # Führt einen verändernden Befehl aus — im Trockenlauf nur anzeigen.
    if [ "${HORSTI_SETUP_DRYRUN:-0}" = "1" ]; then
        say "  [Trockenlauf] $*"
        return 0
    fi
    "$@"
}

say "══════════════════════════════════════════════════════════"
say " Horsti: NVIDIA-Treiber und CUDA automatisch einrichten"
say " Protokoll: $LOG  ·  $(date '+%d.%m.%Y %H:%M')"
say "══════════════════════════════════════════════════════════"
echo

# ── 0. Umgebung ──────────────────────────────────────────────────────────────
if ! command -v apt-get >/dev/null 2>&1; then
    fail "Dieses Skript unterstützt nur Debian/Ubuntu/Mint (apt nicht gefunden)."
    finish 3
fi

# ── 1. GPU erkennen ──────────────────────────────────────────────────────────
GPU_LINE="$(lspci -nn 2>/dev/null | grep -iE 'vga|3d' | grep -i nvidia | head -1)"
TESTMODE="${HORSTI_SETUP_TEST:-}"
if [ -z "$GPU_LINE" ] && [ -z "$TESTMODE" ]; then
    ok "Keine NVIDIA-Grafikkarte gefunden — nichts zu tun."
    say "  (AMD- und Intel-Grafik funktioniert unter Linux ohne Zusatztreiber.)"
    finish 0
fi
[ -n "$GPU_LINE" ] && say "Gefundene Karte: ${GPU_LINE#*: }"
if lspci -nn 2>/dev/null | grep -iE 'vga|3d' | grep -qi intel; then
    warn "Hybrid-System (Intel + NVIDIA) erkannt — die Installation funktioniert, die"
    warn "NVIDIA-Karte wird je nach Einstellung nur bei Bedarf benutzt (PRIME)."
fi

# ── 2. Treiber-Empfehlung (Distro-Datenbank statt eigener Tabellen) ─────────
if ! command -v ubuntu-drivers >/dev/null 2>&1; then
    say "Installiere Erkennungswerkzeug (ubuntu-drivers-common) ..."
    run sudo apt-get install -y ubuntu-drivers-common || { fail "Installation fehlgeschlagen."; finish 3; }
fi

case "$TESTMODE" in
    alt)    CANDIDATES="nvidia-390" ;;
    kepler) CANDIDATES="nvidia-driver-470" ;;
    modern) CANDIDATES="$(ubuntu-drivers devices 2>/dev/null | grep -oE 'nvidia-driver-[0-9]+' | sort -u)" ;;
    *)      CANDIDATES="$(ubuntu-drivers devices 2>/dev/null | grep -oE 'nvidia-driver-[0-9]+' | sort -u)" ;;
esac

# Höchste angebotene Treiber-Hauptversion ermitteln.
BEST=0
for c in $CANDIDATES; do
    v="$(echo "$c" | grep -oE '[0-9]+$')"
    [ -n "$v" ] && [ "$v" -gt "$BEST" ] && BEST="$v"
done

# Zu-alt-Grenze: unterhalb der GTX-700er-Reihe (Kepler) bietet die Datenbank
# höchstens 390er-Treiber an. Kepler selbst bekommt 470.
if [ "$BEST" -lt 470 ]; then
    echo
    fail "Diese NVIDIA-Grafikkarte ist älter als die GTX-700er-Reihe."
    say  "   Mit dieser Karte ist ${C_RED}keine lokale KI${C_OFF} sinnvoll möglich — es gibt keine"
    say  "   passenden aktuellen Treiber mehr. Horsti kann trotzdem mit einem"
    say  "   Online-Modell (OpenRouter, bezahlt) oder einem KI-Server auf einem"
    say  "   anderen Rechner im Netzwerk benutzt werden."
    finish 2
fi
ok "Empfohlener Treiber: nvidia-driver-$BEST"

# ── 3. Ist-Zustand & Kein-Downgrade-Regel ───────────────────────────────────
CURRENT=0
if command -v nvidia-smi >/dev/null 2>&1; then
    CURRENT="$(nvidia-smi --query-gpu=driver_version --format=csv,noheader 2>/dev/null | head -1 | cut -d. -f1)"
    CURRENT="${CURRENT:-0}"
fi
if [ "$CURRENT" = "0" ]; then
    CURRENT="$(dpkg -l 'nvidia-driver-*' 2>/dev/null | awk '/^ii/{print $2}' | grep -oE '[0-9]+$' | sort -n | tail -1)"
    CURRENT="${CURRENT:-0}"
fi
NOUVEAU=0; [ -d /sys/module/nouveau ] && NOUVEAU=1

INSTALL_DRIVER=1
if [ "$CURRENT" -ge "$BEST" ] && [ "$CURRENT" -gt 0 ]; then
    ok "Installierter Treiber ($CURRENT) ist gleich neu oder neuer als der Kandidat ($BEST)."
    say "  Es wird NICHT heruntergestuft — Treiber-Schritt wird übersprungen."
    INSTALL_DRIVER=0
elif [ "$CURRENT" -gt 0 ]; then
    say "Installierter Treiber: $CURRENT → wird auf $BEST aktualisiert."
elif [ "$NOUVEAU" = "1" ]; then
    warn "Aktuell läuft der offene nouveau-Treiber — für KI unbrauchbar, wird ersetzt."
fi

# ── 4. Installation ──────────────────────────────────────────────────────────
if [ "$INSTALL_DRIVER" = "1" ]; then
    say ""
    say "Bereite Installation vor (Paketlisten, Kernel-Bausteine) ..."
    run sudo apt-get update -qq
    run sudo apt-get install -y "linux-headers-$(uname -r)" dkms build-essential \
        || { fail "Kernel-Header/DKMS konnten nicht installiert werden."; finish 3; }

    # Secure Boot: den Nutzer VOR der Installation auf das MOK-Menü vorbereiten.
    if command -v mokutil >/dev/null 2>&1 && mokutil --sb-state 2>/dev/null | grep -qi enabled; then
        echo
        warn "SECURE BOOT IST AKTIV — bitte genau lesen:"
        say  "   Bei der Installation wirst du nach einem Passwort für 'MOK' gefragt"
        say  "   (frei wählbar, z.B. 12345678). Beim NÄCHSTEN NEUSTART erscheint ein"
        say  "   blaues Menü: dort ${C_YEL}»Enroll MOK« → Continue → Yes${C_OFF} wählen und dieses"
        say  "   Passwort eingeben. OHNE diesen Schritt lädt der Treiber nicht!"
        echo
        read -r -p "Verstanden? Enter zum Fortfahren ... " _ 2>/dev/null || true
    fi

    say "Installiere nvidia-driver-$BEST (das dauert einige Minuten) ..."
    run sudo apt-get install -y "nvidia-driver-$BEST" \
        || { fail "Treiber-Installation fehlgeschlagen — Details in $LOG."; finish 3; }
    ok "Treiber nvidia-driver-$BEST installiert."
fi

# ── 5. CUDA-Compiler (nvcc), passend zum Treiber ─────────────────────────────
# Ubuntus eigenes nvidia-cuda-toolkit-Paket hinkt NVIDIAs echtem Toolkit oft weit
# hinterher (z.B. nur 12.4, obwohl der Treiber längst 13.x trägt). Primärquelle ist
# daher NVIDIAs eigenes CUDA-Apt-Repo; das alte Ubuntu-Paket bleibt Fallback, falls
# das Netz-Repo nicht erreichbar ist. Nur die CUDA-HAUPTversion wird vom Treiber
# abgeleitet — die exakte Minor-Anforderung steckt nicht maschinenlesbar in den
# Paketen, also übernimmt apt (über das unversionierte cuda-toolkit-<major>-Meta-
# paket) automatisch die neueste zum Major passende Version.
DRV=$(( CURRENT > BEST ? CURRENT : BEST ))
cuda_major() {
    if   [ "$1" -ge 580 ]; then echo "13"
    elif [ "$1" -ge 525 ]; then echo "12"
    else                        echo ""; fi
}
CUDAMAJOR="$(cuda_major "$DRV")"

install_cuda_from_ubuntu_repo() {
    # Alter Fallback-Pfad: Ubuntus eigenes, oft veraltetes Paket.
    max_cuda_ubuntu() {
        if   [ "$1" -ge 570 ]; then echo "12.8"
        elif [ "$1" -ge 550 ]; then echo "12.4"
        elif [ "$1" -ge 535 ]; then echo "12.2"
        elif [ "$1" -ge 525 ]; then echo "12.0"
        else                        echo "11.4"; fi
    }
    local maxcuda repo_cuda
    maxcuda="$(max_cuda_ubuntu "$DRV")"
    repo_cuda="$(apt-cache show nvidia-cuda-toolkit 2>/dev/null | grep -m1 '^Version:' | grep -oE '[0-9]+\.[0-9]+' | head -1)"
    if [ -z "$repo_cuda" ]; then
        warn "Kein nvidia-cuda-toolkit in den Paketquellen gefunden — nvcc wird übersprungen."
    elif [ "$(printf '%s\n%s\n' "$repo_cuda" "$maxcuda" | sort -V | tail -1)" = "$maxcuda" ]; then
        say "Installiere CUDA-Compiler (nvidia-cuda-toolkit $repo_cuda, groß — dauert) ..."
        run sudo apt-get install -y nvidia-cuda-toolkit \
            || warn "nvcc-Installation fehlgeschlagen — Treiber funktioniert trotzdem."
    else
        warn "Das Paket-CUDA ($repo_cuda) ist NEUER, als Treiber $DRV verträgt (max. $maxcuda)."
        say  "   Kombination wäre kaputt — nvcc wird übersprungen. Empfehlung für diese"
        say  "   Karte: llama.cpp ohne CUDA bauen (Vulkan- oder CPU-Variante)."
    fi
}

install_cuda_from_nvidia_repo() {
    # NVIDIAs Netz-Repo idempotent einrichten (cuda-keyring), dann das passende
    # Major-Metapaket installieren. Best effort — jeder Fehlschlag fällt auf den
    # Ubuntu-Weg zurück.
    if ! command -v curl >/dev/null 2>&1; then
        return 1
    fi
    if ! dpkg -l cuda-keyring >/dev/null 2>&1; then
        local os_ver ubuntu_dir base url tmp candidates
        os_ver="$(. /etc/os-release 2>/dev/null; echo "$VERSION_ID" | tr -d '.')"
        candidates="$os_ver 2404 2204"
        base=""
        for ubuntu_dir in $candidates; do
            url="https://developer.download.nvidia.com/compute/cuda/repos/ubuntu${ubuntu_dir}/x86_64"
            if curl -fsSL -o /dev/null "$url/cuda-keyring_1.1-1_all.deb" 2>/dev/null; then
                base="$url"
                break
            fi
        done
        if [ -z "$base" ]; then
            warn "NVIDIAs CUDA-Repo ist nicht erreichbar — weiche auf Ubuntus eigenes Paket aus."
            return 1
        fi
        tmp="$(mktemp --suffix=.deb)"
        if ! curl -fsSL -o "$tmp" "$base/cuda-keyring_1.1-1_all.deb"; then
            warn "Download von cuda-keyring fehlgeschlagen — weiche auf Ubuntus eigenes Paket aus."
            rm -f "$tmp"
            return 1
        fi
        say "Richte NVIDIAs offizielles CUDA-Apt-Repo ein ..."
        run sudo dpkg -i "$tmp" || { rm -f "$tmp"; return 1; }
        rm -f "$tmp"
        run sudo apt-get update -qq || return 1
    fi
    say "Installiere CUDA-Compiler (cuda-toolkit-$CUDAMAJOR aus NVIDIAs Repo, groß — dauert) ..."
    run sudo apt-get install -y "cuda-toolkit-$CUDAMAJOR" || return 1

    # NVIDIAs Netz-Repo setzt nvcc NICHT automatisch auf den PATH (landet unter
    # /usr/local/cuda*/bin) — ohne diesen Eintrag würde nvcc in jedem normalen
    # Terminal fehlen, obwohl es installiert ist.
    if ! command -v nvcc >/dev/null 2>&1 && [ ! -f /etc/profile.d/horsti-cuda.sh ]; then
        say "Trage /usr/local/cuda/bin dauerhaft in den PATH ein ..."
        run bash -c 'echo "export PATH=/usr/local/cuda/bin:\$PATH" | sudo tee /etc/profile.d/horsti-cuda.sh >/dev/null && sudo chmod 644 /etc/profile.d/horsti-cuda.sh'
    fi
}

if command -v nvcc >/dev/null 2>&1; then
    ok "CUDA-Compiler (nvcc) ist bereits installiert: $(nvcc --version | grep -oE 'release [0-9.]+' || true)"
elif [ -n "$CUDAMAJOR" ]; then
    install_cuda_from_nvidia_repo || install_cuda_from_ubuntu_repo
else
    install_cuda_from_ubuntu_repo
fi

# ── 6. Zusammenfassung ───────────────────────────────────────────────────────
echo
say "══════════════════════════════════════════════════════════"
if [ "$INSTALL_DRIVER" = "1" ] && [ "${HORSTI_SETUP_DRYRUN:-0}" != "1" ]; then
    ok "Einrichtung abgeschlossen."
    echo
    warn "JETZT NEU STARTEN — vorher funktioniert der neue Treiber nicht!"
    if command -v mokutil >/dev/null 2>&1 && mokutil --sb-state 2>/dev/null | grep -qi enabled; then
        warn "Beim Neustart: blaues MOK-Menü → »Enroll MOK« → Passwort eingeben!"
    fi
    say "Nach dem Neustart dieses Skript gern noch einmal ausführen — es prüft dann,"
    say "ob alles läuft (nvidia-smi und nvcc)."
else
    if command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi -L >/dev/null 2>&1; then
        ok "Alles in Ordnung: Treiber läuft ($(nvidia-smi --query-gpu=driver_version --format=csv,noheader | head -1))."
        command -v nvcc >/dev/null 2>&1 && ok "nvcc vorhanden." || warn "nvcc fehlt noch (optional für CUDA-Kompilierung)."
    else
        warn "Treiber ist installiert, läuft aber noch nicht — bitte neu starten."
    fi
fi
say "══════════════════════════════════════════════════════════"
finish 0
