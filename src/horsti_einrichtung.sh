#!/usr/bin/env bash
# Horsti-Einrichtung — richtet einen frischen Rechner ein: genau eine Engine
# (llama.cpp oder Strata), dazu Modellordner und optional Bild-Erzeugung (FLUX).
# Läuft sichtbar in einem Terminalfenster und ganz ohne KI.
#
# Die Entscheidungen hat vorher das Installer-Fenster getroffen und sie in die
# Antwortendatei geschrieben (antworten_datei). Diese Routine liest sie, führt sie
# aus und meldet ihren Stand zurück. Gebaut wird nichts an der Engine: llama.cpp
# kommt als Paket, Strata bringt seinen eigenen Installer mit.
set -euo pipefail

# Die Antwortendatei: das Installer-Fenster schreibt sie, diese Routine liest sie.
antworten_datei() {
    printf '%s\n' "$HOME/.local/share/horsti/einrichtung-antworten.txt"
}

# Die Antworten des Installer-Fensters in Variablen legen: eine Zeile je Schlüssel,
# getrennt am ersten Gleichzeichen. Fehlende Datei, fehlender Schlüssel oder leerer
# Wert bedeutet eine leere Variable — eine leere ENGINE heißt später: nachfragen.
# Unbekannte Schlüssel (die Routine schreibt selbst welche zurück) werden ignoriert.
antworten_lesen() {
    local datei zeile schluessel
    datei=$(antworten_datei)
    ENGINE="" BILD="" ORDNER_MODUS="" ORDNER="" FLUX_FASSUNG="" SERVER_ADRESSE=""
    MODELL_VORSCHLAG="" SD_CLI_PFAD="" BILD_ORDNER=""
    [ -f "$datei" ] || return 0
    while IFS= read -r zeile || [ -n "$zeile" ]; do
        case "$zeile" in
            *=*) ;;
            *) continue ;;
        esac
        schluessel=${zeile%%=*}
        case "$schluessel" in
            engine) ENGINE=${zeile#*=} ;;
            bild_erzeugung) BILD=${zeile#*=} ;;
            ordner_modus) ORDNER_MODUS=${zeile#*=} ;;
            ordner) ORDNER=${zeile#*=} ;;
            flux_fassung) FLUX_FASSUNG=${zeile#*=} ;;
            # Was die Routine selbst zurückgibt (Task 9): ein zweiter Lauf weiß dann
            # schon, welche Adresse geprüft dastand.
            server_adresse) SERVER_ADRESSE=${zeile#*=} ;;
            # Was das Installer-Fenster in den Konfigurationsdateien der gefundenen
            # Programme gelesen hat: ein Modellordner, der dort schon drinsteht.
            modell_ordner_vorschlag) MODELL_VORSCHLAG=${zeile#*=} ;;
            # Dasselbe für die Bild-Erzeugung: ein sd-cli, das auf diesem Rechner schon
            # gebaut ist, und der Ordner, in dem die FLUX-Modelle schon liegen. Beides
            # wird benutzt, statt gebaut oder geladen zu werden, was schon da ist.
            sd_cli_pfad) SD_CLI_PFAD=${zeile#*=} ;;
            bild_ordner) BILD_ORDNER=${zeile#*=} ;;
            *) : ;;
        esac
    done < "$datei"
}

# ── Fortschritt für das Installer-Fenster ────────────────────────────────────────
# Die Routine arbeitet in einem Terminalfenster, ihr Text geht also nicht in das
# Installer-Fenster. Geschrieben wird deshalb in eine Datei, die das Fenster jede
# Sekunde ab der letzten bekannten Stelle nachliest.
# Muster: „Fortschritt: <zweig> <bereits>/<gesamt>" — bekannt gegebene Bytes, wenn
# es sie gibt, sonst 0/0: das Fenster zeigt dann einen Balken ohne Zahlenangaben.
fortschritt_datei() {
    printf '%s\n' "$HOME/.local/share/horsti/einrichtung-fortschritt.txt"
}

fortschritt_melden() {   # $1 = Zweig, $2 = bereits, $3 = gesamt
    local datei
    datei=$(fortschritt_datei)
    mkdir -p "$(dirname "$datei")" 2>/dev/null || return 0
    printf 'Fortschritt: %s %s/%s\n' "$1" "${2:-0}" "${3:-0}" >> "$datei"
}

# ── Zieladresse ──────────────────────────────────────────────────────────────────
# 8080 bleibt 8080 (E15): Horsts Willkommens Sonde und das bestehende Server-Skript
# stehen darauf. Aus einer Port-Besetzung entsteht niemals ein anderer Port.
ziel_port() {
    printf '8080\n'
}

# Der Port des Servers, den die Routine am Ende vorfindet: bei llama.cpp und Strata
# 8080 (E15), bei einer fremden Engine der Port der geprüften Adresse. Der Umschalter
# braucht denselben Port, den die Engine wirklich bedient — nicht den eingebauten.
server_port() {   # nimmt die globale SERVER_ADRESSE, sonst ziel_port
    local port
    port=${SERVER_ADRESSE##*:}
    port=${port%%/*}
    case "$port" in
        '' | *[!0-9]*) ziel_port ;;
        *) printf '%s\n' "$port" ;;
    esac
}

# Der Name, mit dem die gewählte Engine im Terminal angesprochen wird.
engine_anzeige() {   # nimmt die globale ENGINE
    case "$ENGINE" in
        llama)    printf 'llama.cpp\n' ;;
        strata)   printf 'Strata\n' ;;
        ollama)   printf 'Ollama\n' ;;
        lmstudio) printf 'LM Studio\n' ;;
        *)        printf '%s\n' "$ENGINE" ;;
    esac
}

# Ollama und LM Studio (E14): sie werden gefunden, aber nie installiert. Die Routine
# kann für sie nichts einrichten außer der Adresse.
fremde_engine() {   # $1 = Engine
    case "$1" in ollama | lmstudio) return 0 ;; *) return 1 ;; esac
}

# Der Port, auf dem das fremde Programm voreingestellt antwortet.
fremder_port() {   # nimmt die globale ENGINE
    case "$ENGINE" in
        ollama)   printf '11434\n' ;;
        lmstudio) printf '1234\n' ;;
        *)        ziel_port ;;
    esac
}

# Die Adresse, die am Ende in Horsts Merkerdatei kommt.
server_adresse_festlegen() {   # $1 = Port
    SERVER_ADRESSE="http://127.0.0.1:$1"
}

# Dieselbe Sonde wie der Willkommens-Dialog: /v1/models.
server_antwortet() {   # $1 = Port
    curl -fs --max-time 3 "http://127.0.0.1:$1/v1/models" >/dev/null 2>&1
}

# Lauscht auf dem Port überhaupt etwas? Belegt ist nicht dasselbe wie bedient (E16).
port_besetzt() {   # $1 = Port
    ss -Htln 2>/dev/null | awk -v ende=":$1" '$4 ~ ende "$"' | grep -q .
}

port_zeiger() {   # $1 = Port — die Zeilen, die das Fenster dem Nutzer zeigen kann
    ss -Htln 2>/dev/null | awk -v ende=":$1" '$4 ~ ende "$"'
}

# ── Frage im Terminal ────────────────────────────────────────────────────────────
# Zwei Anläufe, dann Ruhe (O9). Die zulässigen Antworten werden genannt, eine leere
# Eingabe heißt abbrechen. Ergebnis liegt in ANTWORT.
fragen() {   # $1 = Frage, Rest = zulässige Antworten
    local frage=$1 antwort zeile versuch
    shift
    for versuch in 1 2; do
        printf '\n%s\n' "$frage"
        printf '   zulässig: %s (leer = abbrechen)\n' "$(printf '%s|' "$@" | sed 's/|$//')"
        printf '   deine Antwort: '
        antwort=""
        read -r antwort || antwort=""
        antwort=${antwort//[[:space:]]/}
        for zeile in "$@"; do
            [ "$antwort" = "$zeile" ] && { ANTWORT=$antwort; return 0; }
        done
        printf '\n   Das kenne ich nicht — bitte eine der Antworten oben eintippen.\n'
    done
    ANTWORT=""
    return 1
}

# ── Grafikkarte ──────────────────────────────────────────────────────────────────
# Dasselbe Muster wie das Installer-Fenster: nvidia-smi zuerst, sonst lspci nach der
# PCI-Klasse. Ergebnis: cuda, vulkan, hip oder leer (keine Karte → CPU).
karten_auflisten() {
    lspci 2>/dev/null | grep -Ei 'VGA compatible controller|3D controller|Display controller'
}

# Fehlt die Architekturerkennung, wird nach dem Backend-Paket gefragt — es wird
# nicht geraten (O12, E16).
# Das Ergebnis liegt in der globalen KARTE, nicht auf der Standardausgabe: eine
# Frage ist in einer Befehlsersetzung nicht zu sehen, und genau die würde die
# Kartenbestimmung sonst umgeben.
backend_nachfragen() {
    printf '   Ein Backend ist nicht sicher zu erkennen.\n'
    if ! fragen "Welches Backend-Paket soll für die Grafikkarte installiert werden?" cuda vulkan hip keine; then
        printf '   Ohne diese Antwort wird kein Backend installiert — llama.cpp läuft dann auf der CPU.\n'
        KARTE=""
        return 0
    fi
    [ "$ANTWORT" = "keine" ] && KARTE="" || KARTE=$ANTWORT
    return 0
}

# Setzt die globale KARTE: cuda, vulkan, hip oder leer (keine Karte → CPU).
karte_feststellen() {
    local nvidia karten anzahl name
    KARTE=""
    if command -v nvidia-smi >/dev/null 2>&1; then
        nvidia=$(nvidia-smi --query-gpu=name --format=csv,noheader 2>/dev/null)
        anzahl=$(grep -c . <<<"$nvidia")
        [ "$anzahl" -eq 1 ] && { KARTE=cuda; return 0; }
        if [ "$anzahl" -gt 1 ]; then
            printf '   Es sind mehrere Grafikkarten da:\n'
            sed 's/^/     /' <<<"$nvidia"
            backend_nachfragen
            return 0
        fi
    fi
    if command -v lspci >/dev/null 2>&1; then
        karten=$(karten_auflisten)
        anzahl=$(grep -c . <<<"$karten")
        if [ "$anzahl" -eq 0 ]; then
            printf '   Es wurde keine Grafikkarte gefunden — ohne Karte läuft llama.cpp auf der CPU.\n'
            KARTE=""
            return 0
        fi
        if [ "$anzahl" -gt 1 ]; then
            printf '   Es sind mehrere Grafikkarten da:\n'
            sed 's/^/     /' <<<"$karten"
            backend_nachfragen
            return 0
        fi
        name=$(sed -E 's/^[^:]*:[^:]*: //' <<<"$karten")
        case ${name,,} in
            *amd* | *ati* | *radeon* | *rdna*) KARTE=vulkan; return 0 ;;
            *intel* | *arc*) KARTE=vulkan; return 0 ;;
            # NVIDIA ohne nvidia-smi: der Treiber fehlt, CUDA ist damit nicht erreichbar.
            *) backend_nachfragen; return 0 ;;
        esac
    fi
    printf '   Weder nvidia-smi noch lspci sind vorhanden — die Karte kann nicht festgestellt werden.\n'
    backend_nachfragen
}

backend_paket() {   # nimmt die globale KARTE
    case "$KARTE" in
        cuda) printf 'ggml-cuda\n' ;;
        vulkan) printf 'ggml-vulkan\n' ;;
        hip) printf 'ggml-hip\n' ;;
        *) printf '\n' ;;
    esac
}

# Die Karte wird genau einmal festgestellt. Engine und Bild-Erzeugung brauchen
# dieselbe Auskunft (die Bild-Erzeugung nutzt das festgestellte Backend weiter), und
# dieselbe Frage ein zweites Mal zu stellen wäre keine neue Auskunft.
karte_sichern() {
    [ "${KARTE_GEPRUEFT:-}" = 1 ] && return 0
    KARTE_GEPRUEFT=1
    karte_feststellen
}

# ── Engine-Entscheidung ohne Installer-Fenster (O11) ─────────────────────────────
# Der Notfallweg — „Automatisch einrichten" im Willkommens-Dialog — ruft dieselbe
# Routine auf wie der Installer, aber ohne Fenster davor: es ist keine Antworten-Datei
# da, also ist auch die Engine-Entscheidung nicht da. Die Routine fragt sie dann selbst
# im Terminal, statt stehen zu bleiben. Alles andere (Ordner, Bild-Erzeugung) hat einen
# Standard und wird in der Zusammenfassung genannt.
engine_nachfragen() {
    printf 'Ohne Installer-Fenster ist keine Engine entschieden — ich frage sie hier.\n'
    if ! fragen "Welche Engine soll Horst bedienen? (llama.cpp = Paket der Distribution, Strata = eigenes Programm mit eigenem Modell-Angebot)" llama strata; then
        return 1
    fi
    ENGINE=$ANTWORT
    printf 'Gewählt: %s\n' "$ENGINE"
    return 0
}

# ── Weg llama.cpp (E18: Paket, kein Selbstbau) ───────────────────────────────────
# Kein cmake, kein git clone, keine Bau-Werkzeuge: das Paket llama-cpp aus extra
# bringt /usr/bin/llama-server mit, das Backend-Paket kommt zur Karte dazu.
# E15 und E16 für beide Engine-Wege: 8080 bleibt 8080, ein schon antwortender
# Server wird benutzt, ein belegter Port ohne Antwort wird erfragt.
# Rückgabe: 0 = weitermachen, 2 = Adresse schon gefunden (nichts installieren),
# 1 = der Nutzer hat aufgehört.
port_klaeren() {
    local port versuche=1
    port=$(ziel_port)
    SERVER_ADRESSE=""

    while :; do
        if server_antwortet "$port"; then
            server_adresse_festlegen "$port"
            printf 'Auf Port %s antwortet schon ein Server — dieser wird benutzt.\n' "$port"
            printf 'Es wird nichts installiert, nichts aktualisiert und nichts gestartet.\n'
            DIENST_ENTSCHEID=schon_da
            return 2
        fi
        if port_besetzt "$port"; then
            printf 'Auf Port %s lauscht etwas, das kein KI-Dienst ist:\n' "$port"
            port_zeiger "$port" | sed 's/^/     /'
            if ! fragen "Was soll geschehen? (frei_gegeben = ich habe den Port freigemacht und soll es noch einmal versuchen, weiter = trotzdem einrichten, abbrechen = aufhören)" frei_gegeben weiter abbrechen; then
                return 1
            fi
            case "$ANTWORT" in
                weiter) return 0 ;;
                frei_gegeben)
                    if [ "$versuche" -gt 0 ]; then
                        versuche=$((versuche - 1))
                        continue
                    fi
                    printf 'Der Port %s ist immer noch belegt. Ich lasse es dabei bewenden.\n' "$port"
                    return 1 ;;
                *) return 1 ;;
            esac
        fi
        return 0
    done
}

llama_einrichten() {
    local port_status=0 karte backend
    port_klaeren || port_status=$?
    if [ "$port_status" -eq 1 ]; then return 1; fi
    if [ "$port_status" -eq 2 ]; then return 0; fi

    if pacman -Qq llama-cpp >/dev/null 2>&1; then
        printf 'llama.cpp ist schon installiert (Paket llama-cpp) — es wird nicht noch einmal installiert.\n'
        DIENST_ENTSCHEID=paket_vorhanden
        DIENST_PAKETE="llama-cpp"
    else
        karte_sichern
        backend=$(backend_paket)
        printf 'Festgestellte Karte: %s\n' "${KARTE:-keine}"
        local pakete=(llama-cpp)
        [ -n "$backend" ] && pakete+=("$backend")
        printf 'Installiere die Pakete: %s\n' "${pakete[*]}"
        fortschritt_melden llama-cpp 0 0
        if ! pkexec pacman -S --needed --noconfirm "${pakete[@]}"; then
            printf 'Die Installation von llama.cpp ist fehlgeschlagen.\n'
            DIENST_ENTSCHEID=fehlgeschlagen
            return 1
        fi
        DIENST_ENTSCHEID=paket_neu
        DIENST_PAKETE="${pakete[*]}"
    fi

    umgebung_conf_schreiben
}

# llama-server hört von sich aus auf 9931, die Dienst-Dateien des Pakets setzen
# keinen Port. Horst klopft auf 8080 — ohne diese Zeile läuft der Server ins Leere.
# Eine schon gesetzte Zeile bleibt stehen: eine vorhandene Entscheidung des Nutzers
# wird nicht übergeschrieben.
umgebung_conf_schreiben() {
    local ordner datei port
    ordner="$HOME/.config/llama/server"
    datei="$ordner/environment.conf"
    port=$(ziel_port)
    if [ -f "$datei" ] && grep -q '^LLAMA_ARG_PORT=' "$datei"; then
        printf 'Der Port steht schon in %s — ich lasse die Zeile unangetastet.\n' "$datei"
        grep '^LLAMA_ARG_PORT=' "$datei" | sed 's/^/     /'
        return 0
    fi
    mkdir -p "$ordner"
    printf 'LLAMA_ARG_PORT=%s\n' "$port" > "$datei"
    printf 'Dem Server wird der Port %s gegeben (%s).\n' "$port" "$datei"
}

# ── Weg Strata (E6: wir geben ab) ────────────────────────────────────────────────
# Strata richtet sich selbst ein und fragt selbst nach Modell und Engine. Die
# Routine lädt nur sein Installations-Skript, wartet auf dessen Ende, gibt das
# Terminal an `strata launch` weiter und verifiziert erst danach die Adresse.
strata_arbeitsordner() {
    printf '%s\n' "$HOME/.local/share/horsti/einrichtung"
}

# Strata in Release-Form (Stufe 7): sein Ordner unter ~/.local/share und die
# Verknüpfung ~/.local/bin/strata.
strata_da() {
    [ -e "$HOME/.local/share/strata/terminal/current" ] || [ -x "$HOME/.local/bin/strata" ]
}

# Erfolg nur, wenn die Routen antworten, die diese Engine bedienen muss — die Doku warnt
# ausdrücklich, dass ein guter Rückgabewert von `strata launch` nicht heißt, dass etwas
# bedient. /health ist llama.cpp-nativ (Horsts eigene Start-Prüfung nutzt genau diese
# Route, src/api/health.rs). Ollama und LM Studio haben keinen /health-Endpunkt: belegt
# am Ollama-Quelltext (server/routes.go, abgefragt am 8.11.2026 — dort stehen
# /api/version, /api/tags, /v1/models und /v1/chat/completions, aber kein /health) und an
# den LM-Studio-Docs (eigene Routen /api/v1/… und OpenAI-kompatible /v1/models,
# /v1/chat/completions, ohne /health). Beide beantworten /v1/models, und das ist genau
# die Sonde, die Horsts Willkommens-Dialog benutzt — deshalb ist sie dort die einzige
# geforderte Route.
sonden_fuer() {   # nimmt die globale ENGINE
    case "$ENGINE" in
        ollama | lmstudio) printf '/v1/models\n' ;;
        *)                 printf '/health\n/v1/models\n' ;;
    esac
}

sonden_text() {   # dieselben Routen als Text für Meldungen
    case "$ENGINE" in
        ollama | lmstudio) printf '/v1/models\n' ;;
        *)                 printf '/health und /v1/models\n' ;;
    esac
}

server_pruefen() {   # $1 = Adresse
    local adresse=${1%/} sonde
    for sonde in $(sonden_fuer); do
        curl -fs --max-time 5 "$adresse$sonde" >/dev/null 2>&1 || return 1
    done
    return 0
}

# Was Strata selbst über seine laufende Instanz sagt (`strata launch --status`).
strata_adresse() {
    local ausgabe
    ausgabe=$(strata launch --status 2>/dev/null)
    grep -oE 'https?://[0-9A-Za-z_.:-]+' <<<"$ausgabe" | head -1
}

# Eine Frage mit freier Antwort (eine Adresse aus dem Terminal). Leer heißt abbrechen.
fragen_freitext() {   # $1 = Frage
    local antwort versuch
    for versuch in 1 2; do
        printf '\n%s\n' "$1"
        printf '   deine Antwort: '
        antwort=""
        read -r antwort || antwort=""
        antwort=${antwort//[[:space:]]/}
        if [ -n "$antwort" ]; then
            ANTWORT=$antwort
            return 0
        fi
        printf '\n   Ohne Antwort geht es nicht weiter — bitte die Adresse aus dem Terminal eintippen (leer = abbrechen).\n'
    done
    ANTWORT=""
    return 1
}

# Stratas eigenes Skript meldet den Grund selbst (install.sh:122-126) und räumt
# dabei auf. Eine abgelehnte Prüfung wird nicht noch einmal versucht (O9).
signatur_abgelehnt() {   # $1 = Protokoll
    grep -Eiq 'signature|signatur|checksum|pr[üu]fsumme|sha-256' "$1" 2>/dev/null
}

# Holen und Ausführen sind ein Schritt: fehlgeschlagen heißt ein erneuter Versuch,
# dann Ruhe (O9). Eine abgelehnte Signatur bekommt auch diesen einen nicht.
strata_holen_und_einrichten() {   # $1 = Arbeitsordner, $2 = Protokoll
    local ordner=$1 protokoll=$2
    if ! curl -fsSL https://github.com/Niko1221/Strata/releases/latest/download/install.sh -o "$ordner/install.sh"; then
        printf 'Der Installer von Strata konnte nicht geholt werden.\n'
        : > "$protokoll"
        return 1
    fi
    sh "$ordner/install.sh" 2>&1 | tee "$protokoll"
}

strata_installieren() {
    local ordner protokoll versuch=1
    ordner=$(strata_arbeitsordner)
    mkdir -p "$ordner"
    protokoll="$ordner/install-protokoll.txt"

    printf 'Strata wird über seinen eigenen Installer eingerichtet.\n'
    fortschritt_melden strata 0 0
    while :; do
        if strata_holen_und_einrichten "$ordner" "$protokoll"; then
            return 0
        fi
        if signatur_abgelehnt "$protokoll"; then
            printf 'Stratas eigene Prüfung hat abgelehnt — ich versuche es nicht noch einmal.\n'
            return 1
        fi
        if [ "$versuch" -gt 0 ]; then
            versuch=$((versuch - 1))
            printf '   Ein erneuter Versuch.\n'
            continue
        fi
        printf 'Strata ließ sich nicht einrichten. Ich lasse es dabei bewenden.\n'
        return 1
    done
}

strata_einrichten() {
    local port port_status=0 adresse
    port=$(ziel_port)
    port_klaeren || port_status=$?
    if [ "$port_status" -eq 1 ]; then return 1; fi
    if [ "$port_status" -eq 2 ]; then
        antworten_eintrag server_adresse "$SERVER_ADRESSE"
        return 0
    fi

    if strata_da; then
        printf 'Strata ist schon eingerichtet — es wird nichts heruntergeladen.\n'
        DIENST_ENTSCHEID=strata_vorhanden
    else
        if ! strata_installieren; then
            DIENST_ENTSCHEID=fehlgeschlagen
            return 1
        fi
        DIENST_ENTSCHEID=strata_neu
    fi

    # Strata bringt sein Programm nach ~/.local/bin; auf einer frischen Installation
    # ist dieser Ordner nicht immer im Pfad.
    export PATH="$HOME/.local/bin:$PATH"

    printf '\nStrata fragt jetzt selbst nach Modell und Engine — in diesem Terminal.\n'
    strata launch

    # Die Adresse wird nachgeschaut, nicht angenommen: erst Stratas eigene Auskunft,
    # dann die Sonde auf dem Ziel-Port, dann die Frage an den Nutzer.
    adresse=$(strata_adresse)
    if [ -n "$adresse" ] && ! server_pruefen "$adresse"; then
        printf 'Strata nennt %s, aber dort antwortet nichts.\n' "$adresse"
        adresse=""
    fi
    if [ -z "$adresse" ] && server_pruefen "http://127.0.0.1:$port"; then
        adresse="http://127.0.0.1:$port"
    fi
    if [ -z "$adresse" ]; then
        printf 'Es wurde kein Server gefunden, der auf %s antwortet.\n' "$(sonden_text)"
        if ! fragen_freitext "Welche Adresse hat Strata in diesem Terminal gedruckt?"; then
            return 1
        fi
        adresse=$ANTWORT
        if ! server_pruefen "$adresse"; then
            printf '%s antwortet nicht auf %s — ich trage die Adresse nicht ein.\n' "$adresse" "$(sonden_text)"
            return 1
        fi
    fi

    server_adresse_festlegen_von "$adresse"
    printf 'Geprüfte Adresse: %s\n' "$SERVER_ADRESSE"
    antworten_eintrag server_adresse "$SERVER_ADRESSE"
}

# ── Weg Ollama / LM Studio (E14: gefunden, aber nie installiert) ──────────────────
# Diese Programme werden nicht installiert, nicht gestartet und nicht verändert. Die
# Routine prüft nur, ob schon etwas antwortet, und merkt die Adresse für Horst. Eine
# Adresse wird nicht erfunden (E16): ohne Antwort wird gefragt, und ohne geprüfte Antwort
# bleibt sie leer — die Zusammenfassung sagt das.
# Rückgabe: 0 = weitermachen (auch ohne Adresse), 1 = der Nutzer hat aufgehört.
fremde_einrichten() {
    local adresse=${SERVER_ADRESSE%/} port
    port=$(fremder_port)
    printf '%s wird nicht installiert und nicht gestartet — geprüft wird nur, ob es schon antwortet.\n' "$(engine_anzeige)"

    if [ -n "$adresse" ] && ! server_pruefen "$adresse"; then
        printf 'Die angekündigte Adresse %s antwortet nicht auf %s.\n' "$adresse" "$(sonden_text)"
        adresse=""
    fi
    if [ -z "$adresse" ] && server_antwortet "$port"; then
        adresse="http://127.0.0.1:$port"
    fi
    if [ -z "$adresse" ]; then
        printf 'Auf Port %s antwortet nichts — %s läuft hier gerade nicht.\n' "$port" "$(engine_anzeige)"
        if ! fragen "Was soll geschehen? (gestartet = ich habe $(engine_anzeige) jetzt gestartet, ich soll noch einmal nachsehen; abbrechen = aufhören)" gestartet abbrechen; then
            return 1
        fi
        case "$ANTWORT" in
            gestartet)
                if server_antwortet "$port"; then
                    adresse="http://127.0.0.1:$port"
                else
                    printf 'Auf Port %s antwortet immer noch nichts.\n' "$port"
                fi ;;
            *) return 1 ;;
        esac
    fi

    if [ -z "$adresse" ]; then
        DIENST_ENTSCHEID=fremd_ohne_adresse
        printf '%s ist installiert, aber es antwortet kein Server — ohne Adresse kann Horst nichts anfangen.\n' "$(engine_anzeige)"
        return 0
    fi

    server_adresse_festlegen_von "$adresse"
    DIENST_ENTSCHEID=fremd_benutzt
    printf 'Geprüfte Adresse: %s (antwortet auf %s)\n' "$SERVER_ADRESSE" "$(sonden_text)"
    antworten_eintrag server_adresse "$SERVER_ADRESSE"
    return 0
}

# ── Modellordner und Modell ──────────────────────────────────────────────────────
# Es wird nicht nach einem Modellordner gesucht (E10): der Ordner steht fest, bevor
# nach Modellen gesehen wird, und geschaut wird danach nur in diesem Ordner — keine
# Suche über Laufwerke, kein Hinuntersteigen in Unterordner.
standard_modellordner() {   # nimmt die globale ENGINE
    case "$ENGINE" in
        strata) printf '%s\n' "$HOME/.local/share/strata" ;;
        llama)  printf '/usr/share/llama/models\n' ;;
        *)      printf '\n' ;;
    esac
}

# Setzt das globale MODELL_ORDNER. „eigen" ohne angekommenen Pfad ist kein Ordner:
# dann wird der Standard genommen und das gesagt. Ohne Engine-Entscheidung wird kein
# Standardordner geraten — ein Name wird vorausgesetzt, nicht erraten (E10).
# Rückgabe: 0 = Ordner bestimmt, 1 = ohne Engine ist kein Ordner zu bestimmen.
modellordner_bestimmen() {
    MODELL_ORDNER=""
    if [ "$ORDNER_MODUS" = "eigen" ] && [ -n "$ORDNER" ]; then
        MODELL_ORDNER=$ORDNER
    else
        [ "$ORDNER_MODUS" = "eigen" ] &&
            printf 'Ein eigener Ordner war angekündigt, aber es ist kein Pfad angekommen — es wird der Standardordner genommen.\n'
        MODELL_ORDNER=$(standard_modellordner)
        if [ -z "$MODELL_ORDNER" ]; then
            printf 'Ohne Engine-Entscheidung ist kein Standardordner zu bestimmen — nach einem Modell wird dann nicht gefragt.\n'
            return 1
        fi
    fi
    printf 'Modellordner: %s\n' "$MODELL_ORDNER"
    return 0
}

# Die .gguf-Dateien in diesem Ordner, und nur dort. mmproj-Dateien sind die
# Bild-Zusatzmodelle und zählen nicht als Hauptmodell. Ergebnis in den globalen
# Feldern MODELL_DATEIEN und MMPROJ_DATEIEN.
modelle_im_ordner() {   # nimmt das globale MODELL_ORDNER
    local datei name
    MODELL_DATEIEN=() MMPROJ_DATEIEN=()
    [ -d "$MODELL_ORDNER" ] || return 0
    for datei in "$MODELL_ORDNER"/*.gguf; do
        [ -f "$datei" ] || continue
        name=${datei##*/}
        case ${name,,} in
            *mmproj*) MMPROJ_DATEIEN+=("$name") ;;
            *) MODELL_DATEIEN+=("$name") ;;
        esac
    done
    return 0
}

# Die vier Stufen des bestehenden Katalogs (src/horsti_llm_server_setup.sh:219-232),
# Namen und Werte unverändert übernommen. Die Download-Adressen bleiben bei dem
# bestehenden Skript: hier wird nichts angeboten, was dort nicht nachzuschlagen ist.
KAT_NAME=("Qwen3-4B" "Qwen3-8B" "Qwen3-14B" "Qwen3.6-35B-A3B (MoE)")
KAT_DATEI=("Qwen3-4B-UD-Q4_K_XL.gguf" "Qwen3-8B-UD-Q4_K_XL.gguf" \
           "Qwen3-14B-UD-Q4_K_XL.gguf" "Qwen3.6-35B-A3B-MXFP4_MOE.gguf")
KAT_NEED_MB=(2500 5000 9500 22600)
KAT_CTX=(32768 65536 65536 102400)
KAT_MMPROJ=("" "" "" "mmproj-BF16.gguf")

# Zahl mit Tausenderpunkt: 22600 → 22.600
zahl_de() {   # $1 = Zahl
    printf '%s' "$1" | sed -E ':a;s/^([0-9]+)([0-9]{3})$/\1.\2/;ta'
}

# Die Vision-Frage gibt es nur, wenn ein mmproj im Spiel ist: ein Zusatzmodell im
# Ordner oder eine Katalog-Stufe, die eins mitbringt. Die Kandidaten werden als
# Argumente gegeben, damit ein mmproj im Ordner nicht für eine Stufe fragt, die
# keins braucht. Ergebnis: VISION (ja|nein) und MMPROJ.
vision_klaeren() {   # $@ = die mmproj-Dateien, die für dieses Modell im Spiel sind
    local kandidaten=("$@") i nummern=()
    if [ "$#" -eq 0 ]; then
        VISION=nein
        return 0
    fi
    if ! fragen "Sollen mit dem Modell auch Bilder verstanden werden? (braucht das Zusatzmodell mmproj)" ja nein; then
        return 1
    fi
    if [ "$ANTWORT" = "nein" ]; then
        VISION=nein
        printf 'Bilder werden nicht verstanden — ein Zusatzmodell wird nicht gebraucht.\n'
        return 0
    fi
    VISION=ja
    if [ "${#kandidaten[@]}" -eq 1 ]; then
        MMPROJ=${kandidaten[0]}
    else
        for i in "${!kandidaten[@]}"; do
            printf '   %s) %s\n' "$((i + 1))" "${kandidaten[$i]}"
            nummern+=("$((i + 1))")
        done
        if ! fragen "Welches dieser Zusatzmodelle soll genommen werden?" "${nummern[@]}"; then
            return 1
        fi
        MMPROJ=${kandidaten[$((ANTWORT - 1))]}
    fi
    printf 'Zusatzmodell für Bilder: %s\n' "$MMPROJ"
    return 0
}

# Liegt schon ein Modell im Ordner: danach wird gefragt, nicht danach gesucht.
# Ergebnis in MODELL, MODELL_BEZEICHNUNG und MODELL_QUELLE (vorhanden|katalog|keins).
vorhandene_modelle_anbieten() {
    local i name nummern=()
    printf 'In diesem Ordner liegen schon Modelle:\n'
    for i in "${!MODELL_DATEIEN[@]}"; do
        name=${MODELL_DATEIEN[$i]}
        printf '   %s) %s\n' "$((i + 1))" "$name"
        nummern+=("$((i + 1))")
    done
    if ! fragen "Soll eines dieser Modelle genommen werden? (Nummer, oder keine = keines)" "${nummern[@]}" keine; then
        return 1
    fi
    if [ "$ANTWORT" = "keine" ]; then
        MODELL_QUELLE=keins
        printf 'Es wird kein Modell genommen.\n'
        VISION=nein
        return 0
    fi
    i=$((ANTWORT - 1))
    MODELL=${MODELL_DATEIEN[$i]}
    MODELL_BEZEICHNUNG=$MODELL
    MODELL_QUELLE=vorhanden
    printf 'Genommen wird: %s\n' "$MODELL"
    if [ "${#MMPROJ_DATEIEN[@]}" -gt 0 ]; then
        vision_klaeren "${MMPROJ_DATEIEN[@]}"
    else
        VISION=nein
    fi
}

# Liegt kein Modell im Ordner: Angebot für llama.cpp aus dem bestehenden Katalog.
angebot_llama() {
    local i nummern=()
    printf 'In diesem Ordner liegt kein Modell. Zur Auswahl stehen die vier Stufen:\n'
    for i in "${!KAT_NAME[@]}"; do
        printf '   %s) %s — %s MB Modell, Kontext %s\n' \
            "$((i + 1))" "${KAT_NAME[$i]}" "$(zahl_de "${KAT_NEED_MB[$i]}")" "$(zahl_de "${KAT_CTX[$i]}")"
        nummern+=("$((i + 1))")
    done
    if ! fragen "Welche Stufe soll Horst nutzen? (Nummer, oder keine = keine Stufe)" "${nummern[@]}" keine; then
        return 1
    fi
    if [ "$ANTWORT" = "keine" ]; then
        MODELL_QUELLE=keins
        printf 'Es wird keine Stufe gewählt.\n'
        VISION=nein
        return 0
    fi
    i=$((ANTWORT - 1))
    MODELL=${KAT_DATEI[$i]}
    MODELL_BEZEICHNUNG=${KAT_NAME[$i]}
    MODELL_KONTEXT=${KAT_CTX[$i]}
    MODELL_QUELLE=katalog
    printf 'Gewählt: %s (%s, Kontext %s)\n' "$MODELL_BEZEICHNUNG" "$MODELL" "$(zahl_de "$MODELL_KONTEXT")"
    if [ -n "${KAT_MMPROJ[$i]}" ]; then
        vision_klaeren "${KAT_MMPROJ[$i]}"
    else
        VISION=nein
    fi
}

# Modellordner und Modelle bei Ollama und LM Studio: die gehören dem Programm selbst.
# Genommen wird der Ordner, den das Installer-Fenster in der Konfiguration des gefundenen
# Programms gelesen hat — aber nur nach Rückfrage: angezeigt und erfragt, nicht still
# übernommen. Nichts wird angelegt, nichts heruntergeladen, nichts umgeräumt.
# Rückgabe: 0 = Ordner entschieden (auch wenn keiner genommen wurde), 1 = aufgehört.
fremde_modelle_klaeren() {
    local i
    MODELL_ORDNER=""
    MODELL_QUELLE=""
    if [ "$ORDNER_MODUS" = eigen ] && [ -n "$ORDNER" ]; then
        MODELL_ORDNER=$ORDNER
        printf 'Modellordner: %s\n' "$MODELL_ORDNER"
    elif [ -n "$MODELL_VORSCHLAG" ]; then
        printf 'In der Konfiguration von %s steht ein Modellordner: %s\n' "$(engine_anzeige)" "$MODELL_VORSCHLAG"
        if [ -d "$MODELL_VORSCHLAG" ]; then
            MODELL_ORDNER=$MODELL_VORSCHLAG
            modelle_im_ordner
            for i in "${!MODELL_DATEIEN[@]}"; do
                printf '     darin: %s\n' "${MODELL_DATEIEN[$i]}"
            done
        else
            printf '     dieser Ordner existiert nicht (mehr)\n'
        fi
        if ! fragen "Soll dieser Modellordner genommen werden? (ja = nehmen, anderer = ich gebe einen anderen an, keine = nach Modellen wird nicht gefragt)" ja anderer keine; then
            return 1
        fi
        case "$ANTWORT" in
            ja) MODELL_ORDNER=$MODELL_VORSCHLAG ;;
            anderer)
                if ! fragen_freitext "Welcher Modellordner soll es sein?"; then return 1; fi
                MODELL_ORDNER=$ANTWORT ;;
            *) MODELL_ORDNER="" ;;
        esac
    else
        printf 'In der Konfiguration von %s wurde kein Modellordner gefunden.\n' "$(engine_anzeige)"
        if ! fragen "Soll ein Ordner angegeben werden? (angeben = ich gebe einen Pfad an, keine = nach Modellen wird nicht gefragt)" angeben keine; then
            return 1
        fi
        if [ "$ANTWORT" = angeben ]; then
            if ! fragen_freitext "Welcher Modellordner?"; then return 1; fi
            MODELL_ORDNER=$ANTWORT
        fi
    fi

    if [ -z "$MODELL_ORDNER" ]; then
        MODELL_QUELLE=keins
        printf 'Nach Modellen wird nicht gefragt — %s verwaltet seine Modelle selbst.\n' "$(engine_anzeige)"
        return 0
    fi
    MODELL_QUELLE=fremd
    printf 'Modellordner: %s\n' "$MODELL_ORDNER"
    printf '%s verwaltet seine Modelle selbst: es wird nichts heruntergeladen und nichts angelegt.\n' "$(engine_anzeige)"
    return 0
}

# Rückgabe: 0 = weitermachen (auch wenn am Ende kein Modell genommen wurde — das sagt
# die Zusammenfassung), 1 = der Nutzer hat aufgehört.
modell_einrichten() {
    fortschritt_melden modell 0 0
    MODELL="" MODELL_BEZEICHNUNG="" MODELL_KONTEXT="" MODELL_QUELLE="" VISION="" MMPROJ=""
    if fremde_engine "$ENGINE"; then
        fremde_modelle_klaeren || return 1
        return 0
    fi
    modellordner_bestimmen || return 1
    modelle_im_ordner
    if [ "${#MODELL_DATEIEN[@]}" -gt 0 ]; then
        vorhandene_modelle_anbieten
        return $?
    fi
    if [ "$ENGINE" = llama ]; then
        angebot_llama
        return $?
    fi
    # Strata: kein Katalog (E6) — Modell und Quantisierung wählt Strata selbst.
    MODELL_QUELLE=strata
    printf 'Für Strata wird kein Modell angeboten — Strata fragt selbst nach Modell und Quantisierung.\n'
    return 0
}

# Die Adresse, wie sie gefunden wurde (nicht aus einem Port gebaut).
server_adresse_festlegen_von() {   # $1 = Adresse
    SERVER_ADRESSE=${1%/}
}

# Einen Schlüssel in die Antwortendatei schreiben oder ersetzen — die Routine gibt
# ihre Ergebnisse auf demselben Weg zurück, auf dem sie die Antworten bekommen hat.
antworten_eintrag() {   # $1 = Schlüssel, $2 = Wert
    local datei behelff
    datei=$(antworten_datei)
    mkdir -p "$(dirname "$datei")" 2>/dev/null || return 0
    behelff="$datei.behelf"
    grep -v "^$1=" "$datei" > "$behelff" 2>/dev/null || true
    printf '%s=%s\n' "$1" "$2" >> "$behelff"
    mv "$behelff" "$datei"
}

# ── Bild-Erzeugung (FLUX.2) ──────────────────────────────────────────────────────
# Standard ist FLUX.2 klein: Diffusionsmodell Q6_K, Textencoder Qwen-3-8B, dazu die VAE.
# FLUX.3 Image Klein (destilliert, Qwen3-VL 4B in Q8_0 samt Vision-Stück) wird nur noch
# genommen, wenn die Antwortdatei ausdrücklich `flux_fassung=flux3` sagt — von selbst
# wird diese Fassung nicht mehr gewählt. Der Nutzer will FLUX.3 für Bilder nicht
# (9.11.2026: zu bröselig, Gelbstich); was auf einem Rechner schon an FLUX.3 liegt,
# bleibt liegen, es wird weder gelöscht noch überschrieben. Beide Fassungen benutzen
# dieselbe VAE (docs/flux3.md im stable-diffusion.cpp-Zweig, Stand 8.11.2026).
#
# Für die Bild-Erzeugung gibt es kein Arch-Paket — in der Paketquelle liefern
# stable-diffusion, diffusion und sd-cli jeweils 0 Treffer. Gebaut wird aber nur,
# wenn auf diesem Rechner kein sd-cli zu finden ist: ein zweites sd-cli zu bauen
# kostet Bauzeit und bringt dem Nutzer nichts.
# Der Bauordner liegt im Datenordner von Horst: die Engine braucht keinen Systemordner,
# sie wird nur von diesem Nutzer benutzt, und für den Bau ist keine Wurzel nötig
# (Wurzel wird nur für die Paket-Installation bemüht).
flux_bau_ordner() {
    printf '%s\n' "$HOME/.local/share/horsti/stable-diffusion.cpp"
}

# Die Ordner, die dieser Nutzer im laufenden Betrieb sein Eigen nennt: sein Home und
# jeder home/<nutzer> auf einem echten Datenträger ohne eigenes System — dasselbe
# Muster, nach dem auch das Installer-Fenster sucht. Mehrere Linuxe auf anderen
# Datenträgern werden nicht bemüht, nur der des laufenden Betriebs.
such_ordner() {
    local name zeile ziel frei probe
    name=$(id -un 2>/dev/null)
    [ -n "$name" ] || name=${USER:-benutzer}
    printf '%s\n' "$HOME"
    while IFS= read -r zeile || [ -n "$zeile" ]; do
        set -- $zeile
        [ "$#" -ge 3 ] || continue
        case "$2" in
            proc | sysfs | devtmpfs | tmpfs | devpts | cgroup | cgroup2 | pstore | \
            securityfs | debugfs | tracefs | configfs | fusectl | mqueue | bpf | \
            autofs | binfmt_misc | ramfs | nsfs | overlay | squashfs | iso9660 | udf) continue ;;
        esac
        ziel=${2//\\040/ }
        # Ein Datenträger mit eigener Linux-Installation ist ein anderes Betriebsystem:
        # sein home/<nutzer> gehört zu dem Betrieb und wird nicht durchsucht.
        [ -e "$ziel/etc/os-release" ] && continue
        probe="$ziel/home/$name"
        [ -d "$probe" ] && printf '%s\n' "$probe"
    done < /proc/mounts
}

# Der Grundordner über dem FLUX-Ordner: der Fund des Fensters, sonst der Modellordner
# der Engine. Ist der Fund selbst schon ein FLUX-Ordner, wird sein Vater genommen —
# die Fassungen liegen nebeneinander (flux-2-klein-9b/ neben flux-3-image-klein/).
flux_modelle_grund() {   # nimmt BILD_ORDNER, sonst MODELL_ORDNER
    local ordner=${BILD_ORDNER:-}
    [ -n "$ordner" ] || ordner=${MODELL_ORDNER:-}
    [ -n "$ordner" ] || { printf '\n'; return 0; }
    case "$(basename "$ordner")" in
        flux-2-klein-9b | flux-3-image-klein) dirname "$ordner" ;;
        *) printf '%s\n' "$ordner" ;;
    esac
}

# Die FLUX-Modelle kommen in einen Unterordner des Modellordners, nicht flach hinein:
# die Modellauswahl sammelt *.gguf nur in der obersten Stufe (E10) — flach abgelegt
# würde beim nächsten Lauf ein Bildmodell als Sprachmodell angeboten. Innerhalb
# dieses Unterordners liegt die Diffusion flach, Encoder und VAE in ihren Unterordnern.
flux_modell_ordner() {   # nimmt FLUX_FASSUNG und den Grundordner
    local grund
    grund=$(flux_modelle_grund)
    case "$FLUX_FASSUNG" in
        flux3) printf '%s/flux-3-image-klein\n' "$grund" ;;
        *)     printf '%s/flux-2-klein-9b\n' "$grund" ;;
    esac
}

# Wo nach vorhandenen Modellen gesehen wird: der FLUX-Ordner selbst, sein Grundordner
# und die FLUX-Ordner daneben. Der VAE von FLUX.2 ist auch der von FLUX.3 — wer ihn
# schon hat, soll ihn nicht noch einmal herunterladen.
flux_such_ordner() {   # nimmt den FLUX-Ordner als $1
    local ordner=$1 grund
    grund=$(dirname "$ordner")
    printf '%s\n' "$ordner" "$grund"
    [ -d "$grund" ] || return 0
    find "$grund" -maxdepth 1 -mindepth 1 -type d -name 'flux-*' -print 2>/dev/null
}

# Die Bau-Pakete sind in der Paketquelle nachgeschlagen (alle vorhanden). git und make
# stehen nicht in der Planliste, werden aber gebraucht: geklont wird mit git, und cmake
# stellt auf Arch Makefiles her — make gehört zu base-devel, nicht zur Grundgruppe base.
flux_bau_pakete() {   # nimmt die globale KARTE
    local pakete=(cmake git make glslang spirv-tools vulkan-headers opencl-clhpp openblas lapack)
    case "$KARTE" in
        cuda)   pakete+=(cuda) ;;
        vulkan) pakete+=(vulkan-icd-loader) ;;
    esac
    printf '%s\n' "${pakete[@]}"
}

# Die Bauteile der gewählten Fassung, je Zeile „Rolle|Unterordner|Suchmuster|Adresse|Byte".
# Die Größen sind gemessen (Huggingface-Abfrage am 8.11.2026), nicht geschätzt. Das
# Suchmuster nimmt auch eine andere Güte desselben Modells, die schon auf dem Rechner
# liegt — ein anderes Modell nimmt es nicht: FLUX.3 rechnet mit Qwen3-VL, FLUX.2 mit
# dem Qwen-3-8B-Encoder. FLUX.2 ist der Standard-Arm (unten, als *), die FLUX.3-Adressen
# bleiben stehen, weil die Fassung ausdrücklich weiterbenutzt werden kann, wo sie schon
# liegt — genommen wird sie nur bei `flux_fassung=flux3`.
flux_rollen() {   # nimmt FLUX_FASSUNG
    local grund="https://huggingface.co"
    case "$FLUX_FASSUNG" in
        flux3)
            printf 'diffusion||flux3-image-klein-*.gguf|%s/leejet/flux-3-image-klein-GGUF/resolve/main/flux3-image-klein-Q6_K.gguf|4874083520\n' "$grund"
            printf 'encoder|text_encoders|Qwen3VL-4B-Instruct-*.gguf|%s/Qwen/Qwen3-VL-4B-Instruct-GGUF/resolve/main/Qwen3VL-4B-Instruct-Q8_0.gguf|4280406144\n' "$grund"
            printf 'mmproj|text_encoders|mmproj-Qwen3VL-4B-*.gguf|%s/Qwen/Qwen3-VL-4B-Instruct-GGUF/resolve/main/mmproj-Qwen3VL-4B-Instruct-F16.gguf|836180256\n' "$grund"
            # Die VAE von FLUX.2 ist die VAE von FLUX.3 (docs/flux3.md). Die Originalstelle
            # bei black-forest-labs ist lizanzpflichtig (401 ohne Zugang) — Comfy-Org liefert
            # dieselbe Datei frei.
            printf 'vae|vae|flux2-vae.safetensors|%s/Comfy-Org/flux2-klein-9B/resolve/main/split_files/vae/flux2-vae.safetensors|336211292\n' "$grund" ;;
        *)  # Standard: FLUX.2 klein
            printf 'diffusion||flux-2-klein-9b-*.gguf|%s/unsloth/FLUX.2-klein-9B-GGUF/resolve/main/flux-2-klein-9b-Q6_K.gguf|7865162016\n' "$grund"
            printf 'encoder|text_encoders|qwen_3_8b*.safetensors|%s/Comfy-Org/flux2-klein-9B/resolve/main/split_files/text_encoders/qwen_3_8b_fp8mixed.safetensors|8664848742\n' "$grund"
            printf 'vae|vae|flux2-vae.safetensors|%s/Comfy-Org/flux2-klein-9B/resolve/main/split_files/vae/flux2-vae.safetensors|336211292\n' "$grund" ;;
    esac
}

# FLUX.2 klein bleibt bei dem, was auf diesem Rechner geprüft ist: 12 Schritte, Vielfache
# von 8 — das ist der Standard, auch für einen Rechner, der nichts anderes bestellt.
# FLUX.3 Image Klein ist destilliert: 16 Schritte bei cfg 1,0, Bildmaße nur als Vielfache
# von 16 (Rezept flux3-klein im stable-diffusion.cpp-Zweig) — nur bei ausdrücklichem Wunsch.
flux_fassung_setzen() {   # nimmt FLUX_FASSUNG, setzt FLUX_SCHRITTE FLUX_MASSVIELE
    local zusatz=""
    case "$FLUX_FASSUNG" in
        flux3) FLUX_FASSUNG=flux3 FLUX_SCHRITTE=16 FLUX_MASSVIELE=16
               zusatz=" samt Vision-Stück (mmproj)" ;;
        *)     FLUX_FASSUNG=flux2 FLUX_SCHRITTE=12 FLUX_MASSVIELE=8 ;;
    esac
    printf 'FLUX-Fassung %s: Diffusion, Textencoder%s und VAE — %s Schritte, Bildmaße als Vielfache von %s.\n' \
        "$FLUX_FASSUNG" "$zusatz" "$FLUX_SCHRITTE" "$FLUX_MASSVIELE"
}

# Erst suchen, dann laden: was in den Suchordnern schon liegt, wird benutzt und nicht
# noch einmal geholt. Je Rolle entsteht FLUX_PFAD_<rolle>; was fehlt, kommt in
# FLUX_FEHLEND als „Zielpfad|Adresse|Byte“ und in FLUX_GESAMT_MB als deren Summe.
# Ein Fund anderer Güte (anderer Buchstabe hinter dem Querstrich) zählt als vorhanden —
# der Nutzer soll nicht zweimal dasselbe Modell herunterladen.
flux_modelle_suchen() {   # $1 = FLUX-Ordner; setzt FLUX_PFAD_*, FLUX_FEHLEND, FLUX_GESAMT_MB
    local eintrag rolle unterordner muster url byte ordner treffer ziel gesamt=0
    FLUX_PFAD_diffusion="" FLUX_PFAD_encoder="" FLUX_PFAD_mmproj="" FLUX_PFAD_vae=""
    FLUX_FEHLEND=() FLUX_GESAMT_MB=0
    while IFS= read -r eintrag; do
        rolle=${eintrag%%|*}
        eintrag=${eintrag#*|}
        unterordner=${eintrag%%|*}
        eintrag=${eintrag#*|}
        muster=${eintrag%%|*}
        eintrag=${eintrag#*|}
        url=${eintrag%|*}
        byte=${eintrag##*|}
        treffer=""
        for ordner in $(flux_such_ordner "$1"); do
            treffer=$(find "$ordner" -maxdepth 3 -type f -name "$muster" -print -quit 2>/dev/null)
            [ -n "$treffer" ] && break
        done
        if [ -n "$treffer" ]; then
            printf 'schon da (%s): %s\n' "$rolle" "$treffer"
            case "$rolle" in
                diffusion) FLUX_PFAD_diffusion=$treffer ;;
                encoder)   FLUX_PFAD_encoder=$treffer ;;
                mmproj)    FLUX_PFAD_mmproj=$treffer ;;
                vae)       FLUX_PFAD_vae=$treffer ;;
            esac
            continue
        fi
        ziel=$1${unterordner:+/$unterordner}/$(basename "$url")
        FLUX_FEHLEND+=("$rolle|$ziel|$url|$byte")
        case "$byte" in '' | *[!0-9]*) byte=0 ;; esac
        gesamt=$((gesamt + byte))
    done < <(flux_rollen)
    FLUX_GESAMT_MB=$((gesamt / 1048576))
    if [ "${#FLUX_FEHLEND[@]}" -eq 0 ]; then
        printf 'Alle FLUX-Modelle dieses Rechners sind da — es wird nichts geladen.\n'
    else
        printf 'Es fehlt: %s Dateien, zusammen %s MB.\n' \
            "${#FLUX_FEHLEND[@]}" "$(zahl_de "$FLUX_GESAMT_MB")"
    fi
    return 0
}

# Herunterladen soll nichts halbfertig hinterlassen (Entwurf 3.4): erst werden alle
# Adressen geprüft, dann der Platz, dann wird geladen. Abbruch ist ein Abbruch.
flux_modelle_pruefen() {   # $1 = Modellordner für FLUX
    local eintrag url
    for eintrag in "${FLUX_FEHLEND[@]}"; do
        url=${eintrag#*|}      # die Rolle fällt weg
        url=${url#*|}          # der Zielpfad fällt weg
        url=${url%|*}          # die Größe hängt hinten an — sie gehört nicht zur Adresse
        if ! curl -fsI --max-time 15 "$url" >/dev/null 2>&1; then
            printf 'Diese Modell-Datei ist nicht erreichbar: %s\n' "$url"
            printf 'Es wird nichts geladen — ohne diese Dateien rechnet FLUX nicht.\n'
            return 1
        fi
    done
    return 0
}

flux_platz_pruefen() {   # $1 = Ordner
    local frei probe=$1
    # Der Ordner kann noch fehlen — z. B. der Strata-Ordner auf einem Rechner, auf dem
    # schon ein anderer Server antwortet. Gefragt wird der nächstgelegene bestehende Ordner.
    while [ ! -d "$probe" ] && [ "$probe" != "/" ]; do probe=$(dirname "$probe"); done
    frei=$(df -m -- "$probe" 2>/dev/null | tail -1 | awk '{print $4 + 0}')
    case "$frei" in '' | *[!0-9]*) printf 'Der verfügbare Platz konnte nicht gelesen werden.\n'; return 0 ;; esac
    if [ "$frei" -lt "$FLUX_GESAMT_MB" ]; then
        printf 'Zu wenig Platz auf der Platte: %s MB frei, gebraucht werden %s MB.\n' \
            "$(zahl_de "$frei")" "$(zahl_de "$FLUX_GESAMT_MB")"
        return 1
    fi
    printf 'Platz geprüft: %s MB frei, gebraucht werden %s MB.\n' \
        "$(zahl_de "$frei")" "$(zahl_de "$FLUX_GESAMT_MB")"
    return 0
}

flux_modelle_laden() {   # $1 = FLUX-Modellordner; lädt, was flux_modelle_suchen als fehlend gemerkt hat
    local eintrag rolle url groesse ziel pfad mb rest
    if ! flux_modelle_pruefen "$1" || ! flux_platz_pruefen "$MODELL_ORDNER"; then return 1; fi
    if [ "${#FLUX_FEHLEND[@]}" -eq 0 ]; then return 0; fi
    fortschritt_melden flux 0 "$((FLUX_GESAMT_MB * 1048576))"
    for eintrag in "${FLUX_FEHLEND[@]}"; do
        rolle=${eintrag%%|*}
        rest=${eintrag#*|}
        ziel=${rest%%|*}
        rest=${rest#*|}
        url=${rest%|*}
        groesse=${rest##*|}
        pfad=${ziel#"$1"/}
        if [ -f "$ziel" ]; then
            printf '%s ist schon da — es wird nicht noch einmal geladen.\n' "$pfad"
            continue
        fi
        mkdir -p "$(dirname "$ziel")" || return 1
        case "$groesse" in '' | *[!0-9]*) groesse=0 ;; esac
        mb=$((groesse / 1048576))
        printf '%s wird geladen (%s MB).\n' "$pfad" "$(zahl_de "$mb")"
        if ! curl -fL -C - --retry 3 --retry-delay 3 -o "$ziel" "$url"; then
            printf 'Der Download ist fehlgeschlagen: %s\n' "$url"
            printf 'Was schon geladen ist, bleibt stehen — ein erneuter Lauf setzt dort an.\n'
            return 1
        fi
        # Geladen und da: ab jetzt gilt diese Datei als Bauteil der Fassung.
        case "$rolle" in
            diffusion) FLUX_PFAD_diffusion=$ziel ;;
            encoder)   FLUX_PFAD_encoder=$ziel ;;
            mmproj)    FLUX_PFAD_mmproj=$ziel ;;
            vae)       FLUX_PFAD_vae=$ziel ;;
        esac
    done
    return 0
}

# Ein sd-cli auf diesem Rechner: dasselbe Muster wie bei den Engines — erst das, was
# das Installer-Fenster gemeldet hat, dann die üblichen Ordner, dann Horsts eigener
# Bauordner, dann ein einziger Durchgang durch die Home-Ordner des laufenden Betriebs.
# Ein Gefundenen wird benutzt: ein zweites sd-cli zu bauen kostet Bauzeit und bringt
# dem Nutzer nichts. Gebaut wird nur, wenn wirklich nichts zu finden ist.
flux_sd_cli_finden() {   # setzt SD_CLI, leer wenn nichts gefunden wurde
    local kandidat wurzel treffer
    SD_CLI=""
    kandidat=${SD_CLI_PFAD:-}
    if [ -n "$kandidat" ] && [ -x "$kandidat" ]; then
        SD_CLI=$kandidat
        printf 'sd-cli gefunden (vom Fenster gemeldet): %s\n' "$SD_CLI"
        return 0
    fi
    for kandidat in /usr/bin/sd-cli /usr/local/bin/sd-cli \
                    "$HOME/.local/bin/sd-cli" "$HOME/bin/sd-cli" \
                    "$HOME/.local/share/horsti/stable-diffusion.cpp/build/bin/sd-cli"; do
        if [ -x "$kandidat" ]; then
            SD_CLI=$kandidat
            printf 'sd-cli gefunden: %s\n' "$SD_CLI"
            return 0
        fi
    done
    # Die große Suche: ein Durchgang durch die Home-Ordner. Vorher sagen, dass es jetzt
    # kurz dauert — sonst steht ein stillschweigendes Terminal da, während find arbeitet.
    printf 'in den üblichen Ordnern ist kein sd-cli — ich suche in deinen Home-Ordnern, das kann kurz dauern …\n'
    while IFS= read -r wurzel; do
        [ -d "$wurzel" ] || continue
        printf '   ich suche in %s …\n' "$wurzel"
        treffer=$(find "$wurzel" -xdev -type f -perm -u+x -name sd-cli -print -quit 2>/dev/null)
        if [ -n "$treffer" ]; then
            SD_CLI=$treffer
            printf 'sd-cli in der Home-Suche gefunden: %s\n' "$SD_CLI"
            return 0
        fi
        printf '   dort wurde nichts gefunden\n'
    done < <(such_ordner)
    return 1
}

# stable-diffusion.cpp mit Untermodulen (ggml auf eigenem Zweig, cutlass für CUDA).
# Idempotent wie die Engine: ein vorhandener Baum wird aktualisiert, nicht neu geholt.
# Bau mit höchstens 7 Parallelitäten.
flux_engine_bauen() {   # $1 = Bauordner
    local ordner=$1 option=""
    case "$KARTE" in
        cuda)   option=-DSD_CUDA=ON ;;
        vulkan) option=-DSD_VULKAN=ON ;;
        *)      printf 'Für diese Karte wird die Bild-Erzeugung nicht gebaut.\n'; return 1 ;;
    esac
    if [ -d "$ordner/.git" ]; then
        printf 'stable-diffusion.cpp ist schon da — aktualisiert (Untermodule mit).\n'
        if ! git -C "$ordner" pull --ff-only ||
           ! git -C "$ordner" submodule update --init --recursive --depth 1; then
            printf 'Die Aktualisierung von stable-diffusion.cpp ist fehlgeschlagen.\n'
            return 1
        fi
    else
        printf 'stable-diffusion.cpp wird geholt (mit Untermodulen).\n'
        if ! git clone --recursive --depth 1 https://github.com/leejet/stable-diffusion.cpp "$ordner"; then
            printf 'stable-diffusion.cpp konnte nicht geholt werden.\n'
            return 1
        fi
    fi
    printf 'Es wird gebaut: %s\n' "$option"
    if ! cmake -S "$ordner" -B "$ordner/build" "$option"; then
        printf 'Die Bau-Vorbereitung (cmake) ist fehlgeschlagen.\n'
        return 1
    fi
    if ! cmake --build "$ordner/build" -j 7; then
        printf 'Der Bau von sd-cli ist fehlgeschlagen.\n'
        return 1
    fi
    if [ ! -x "$ordner/build/bin/sd-cli" ]; then
        printf 'Das Zielbinary ist nicht entstanden: %s/build/bin/sd-cli\n' "$ordner"
        return 1
    fi
    SD_CLI="$ordner/build/bin/sd-cli"
    printf 'sd-cli ist gebaut: %s\n' "$SD_CLI"
    return 0
}

# Der Pfad des Text-Servers, wie die Routine ihn gerade eingerichtet hat.
server_pfad_bestimmen() {   # nimmt ENGINE
    case "$ENGINE" in
        llama)  printf '%s\n' /usr/bin/llama-server ;;
        strata) printf '%s\n' "$HOME/.local/bin/strata" ;;
        *)      printf '\n' ;;
    esac
}

# Was auf dem Ziel-Port lauscht, wird abgelesen — nicht geraten. Der Befehl dieses
# Prozesses ist das, was der Umschalter nach einem Bild wieder anlaufen lässt.
# %q quotiert jedes Argument einzeln, sonst zerfällt ein Pfad mit Leerzeichen beim
# Wiederholen in zwei Wörter.
startbefehl_ablesen() {   # $1 = Port, setzt das globale STARTBEFEHL
    local pid datei
    STARTBEFEHL=""
    pid=$(ss -Htlnp 2>/dev/null | awk -v ende=":$1" '$4 ~ ende "$"' |
        grep -oE 'pid=[0-9]+' | head -1 | cut -d= -f2)
    [ -n "$pid" ] || return 1
    datei="/proc/$pid/cmdline"
    [ -r "$datei" ] || return 1
    STARTBEFEHL=$(tr '\0' '\n' < "$datei" | while IFS= read -r argument; do
        [ -n "$argument" ] && printf '%q ' "$argument"
    done)
    STARTBEFEHL=${STARTBEFEHL% }
    [ -n "$STARTBEFEHL" ] || return 1
    printf 'Der Startbefehl des Servers ist abgelesen: %s\n' "$STARTBEFEHL"
    return 0
}

# Die Vorlage (src/flux_umschalter.sh, von Horst bereitgestellt) wird auf diese Maschine
# umgestellt: pro Variable eine Zeile. Die Werte kommen über eine Blockdatei und werden
# von awk eingesetzt — kein sed, weil Pfadwerte Rückstriche und Anführungszeichen
# enthalten können und jede Ausdruck-Behandlung daran kaputt geht.
umschalter_schreiben() {   # $1 = Engine, $2 = Server-Pfad, $3 = Modellordner
    local vorlage ziel block
    vorlage="$HOME/.local/share/horsti/flux-umschalter-vorlage.sh"
    ziel="$HOME/.local/share/horsti/flux-umschalter.sh"
    block="$HOME/.local/share/horsti/.maschienenblock"
    if [ ! -f "$vorlage" ]; then
        printf 'Die Umschalter-Vorlage fehlt: %s\n' "$vorlage"
        printf 'Sie stellt Horst bereit (Modul flux_umschalter) — ohne sie wird kein Umschalter geschrieben.\n'
        return 1
    fi
    {
        printf 'MASCHINE_ENGINE=%q\n'        "$1"
        printf 'MASCHINE_SERVER=%q\n'        "$2"
        printf 'MASCHINE_PORT=%q\n'          "$(server_port)"
        printf 'MASCHINE_MODELLORDNER=%q\n'  "$3"
        printf 'MASCHINE_SD_CLI=%q\n'        "$SD_CLI"
        # Die FLUX-Bauteile werden als fertige Pfade übergeben, nicht als Namen, die der
        # Umschalter sich selbst zusammenreimt: ein Fund anderer Güte (andere Quantisierung,
        # eine VAE aus dem FLUX.2-Ordner) hat einen anderen Namen als die Standarddatei.
        printf 'MASCHINE_FLUX_ORDNER=%q\n'   "$(flux_modell_ordner)"
        printf 'MASCHINE_FLUX_DIFFUSION=%q\n' "$FLUX_PFAD_diffusion"
        printf 'MASCHINE_FLUX_ENCODER=%q\n'  "$FLUX_PFAD_encoder"
        printf 'MASCHINE_FLUX_MMPROJ=%q\n'   "$FLUX_PFAD_mmproj"
        printf 'MASCHINE_FLUX_VAE=%q\n'      "$FLUX_PFAD_vae"
        printf 'MASCHINE_FLUX_SCHRITTE=%s\n' "$FLUX_SCHRITTE"
        printf 'MASCHINE_FLUX_MASSVIELE=%s\n' "$FLUX_MASSVIELE"
        printf 'MASCHINE_STARTBEFEHL=%q\n'   "$STARTBEFEHL"
    } > "$block" || return 1
    if ! awk -v blockfile="$block" '
        BEGIN {
            while ((getline zeile < blockfile) > 0) {
                trenner = index(zeile, "=")
                feld = substr(zeile, 1, trenner - 1)
                wert[feld] = substr(zeile, trenner + 1)
            }
            close(blockfile)
        }
        /^MASCHINE_[A-Z_]+=/ {
            feld = $0
            sub(/=.*/, "", feld)
            if (feld in wert) { print feld "=" wert[feld]; next }
        }
        { print }
    ' "$vorlage" > "$ziel"; then
        printf 'Der Umschalter konnte nicht geschrieben werden: %s\n' "$ziel"
        rm -f "$block"
        return 1
    fi
    rm -f "$block"
    if ! chmod 0755 "$ziel"; then
        printf 'Das Ausführbar-Bit konnte nicht gesetzt werden: %s\n' "$ziel"
        return 1
    fi
    UMSCHALTER=$ziel
    printf 'Umschalter geschrieben: %s\n' "$ziel"
    return 0
}

# Merker, damit Horst weiß, dass es die Bild-Erzeugung gibt (Entwurf 3.7). Die
# Skill-Anleitung ist nur Text und entscheidet nichts — verlässlich ist diese Datei.
flux_merker_schreiben() {
    local datei
    datei="$HOME/.local/share/horsti/flux_eingerichtet.json"
    mkdir -p "$(dirname "$datei")" 2>/dev/null || return 1
    printf '{ "sd_cli": "%s", "modelle": "%s", "fassung": "%s", "diffusion": "%s", "textencoder": "%s", "vision": "%s", "vae": "%s", "schritte": %s, "massvielfache": %s, "umschalter": "%s", "seit": "%s" }\n' \
        "$SD_CLI" "$(flux_modell_ordner)" "$FLUX_FASSUNG" "$FLUX_PFAD_diffusion" "$FLUX_PFAD_encoder" \
        "$FLUX_PFAD_mmproj" "$FLUX_PFAD_vae" "$FLUX_SCHRITTE" "$FLUX_MASSVIELE" "$UMSCHALTER" \
        "$(date +%Y-%m-%dT%H:%M:%S)" > "$datei"
    printf 'Merker geschrieben: %s\n' "$datei"
}

# Rückgabe: 0 = eingerichtet oder bewusst nicht gewollt, 1 = angekündigt und fehlgeschlagen.
# Ein Misserfolg hier bricht die Einrichtung nicht ab — die Zusammenfassung sagt, was fehlt.
bild_einrichten() {
    local bau_ordner
    BILD_ENTSCHEID="" SD_CLI="" UMSCHALTER="" FLUX_GESAMT_MB=0
    FLUX_FEHLEND=()
    if [ "$BILD" != ja ]; then
        BILD_ENTSCHEID=abgelehnt
        return 0
    fi
    fortschritt_melden flux 0 0
    karte_sichern
    case "$KARTE" in
        cuda | vulkan) : ;;
        hip)
            printf 'Für ROCm wird die Bild-Erzeugung nicht automatisch eingerichtet — für AMD wird Vulkan gebaut.\n'
            BILD_ENTSCHEID=ohne_backend
            return 0 ;;
        *)
            printf 'Bild-Erzeugung ist ohne Grafikkarte sehr langsam — sie kann später nachgerüstet werden.\n'
            BILD_ENTSCHEID=ohne_karte
            return 0 ;;
    esac
    if [ -z "$MODELL_ORDNER" ]; then
        printf 'Ohne Modellordner ist kein Platz für die FLUX-Modelle — Bild-Erzeugung wird nicht eingerichtet.\n'
        BILD_ENTSCHEID=fehlgeschlagen
        return 1
    fi
    bau_ordner=$(flux_bau_ordner)
    flux_fassung_setzen
    # Erst suchen, dann bauen: ein sd-cli, das auf diesem Rechner schon liegt, wird
    # benutzt. Die Bau-Werkzeuge werden nur bemüht, wenn wirklich gebaut werden muss.
    if ! flux_sd_cli_finden; then
        printf 'Auf diesem Rechner ist kein sd-cli zu finden — stable-diffusion.cpp wird geholt und gebaut.\n'
        if ! flux_bau_pakete_installieren "$bau_ordner"; then
            BILD_ENTSCHEID=fehlgeschlagen
            return 1
        fi
        if ! flux_engine_bauen "$bau_ordner"; then
            BILD_ENTSCHEID=fehlgeschlagen
            return 1
        fi
    fi
    if ! flux_modelle_suchen "$(flux_modell_ordner)"; then
        BILD_ENTSCHEID=fehlgeschlagen
        return 1
    fi
    if ! flux_modelle_laden "$(flux_modell_ordner)"; then
        BILD_ENTSCHEID=fehlgeschlagen
        return 1
    fi
    # Eine Fassung ist nur dann eine Fassung, wenn alle ihre Bauteile benannt sind.
    # Ein unvollständiges FLUX.2 wird nicht still auf FLUX.3 umgestellt: die bestellte
    # Fassung bleibt die bestellte, und die Prüfung darunter sagt, was fehlt. Wer FLUX.3
    # haben will, bestellt ihn in der Antwortdatei (flux_fassung=flux3).
    if [ -z "$FLUX_PFAD_diffusion" ] || [ -z "$FLUX_PFAD_encoder" ] || [ -z "$FLUX_PFAD_vae" ]; then
        printf 'Die FLUX-Bauteile sind nicht alle zusammengekommen — Diffusion, Textencoder und VAE müssen benannt sein.\n'
        BILD_ENTSCHEID=fehlgeschlagen
        return 1
    fi
    if fremde_engine "$ENGINE"; then
        # Der Umschalter hält den Text-Server an und lässt ihn danach wieder anlaufen —
        # er kennt nur llama.cpp und Strata. Für eine fremde Engine ist dieser Weg nicht
        # gebaut: Modelle und sd-cli liegen, das Anhalten bleibt dem Programm selbst.
        printf 'Der Umschalter wird nicht geschrieben: er hält nur llama.cpp und Strata an und startet sie danach neu.\n'
        printf 'Die FLUX-Modelle und sd-cli liegen im Modellordner — Bilder erzeugen geht damit von Hand.\n'
        BILD_ENTSCHEID=ohne_umschalter
        return 0
    fi
    if ! umschalter_schreiben "$ENGINE" "$(server_pfad_bestimmen)" "$MODELL_ORDNER"; then
        BILD_ENTSCHEID=fehlgeschlagen
        return 1
    fi
    flux_merker_schreiben || printf 'Der Merker für die Bild-Erzeugung konnte nicht geschrieben werden.\n'
    BILD_ENTSCHEID=eingerichtet
    return 0
}

# Die Bau-Pakete über ein zweites pkexec — die Engine-Pakete sind schon durch.
# Ein schon vorhandenes Paket wird nicht noch einmal geholt (--needed).
flux_bau_pakete_installieren() {   # $1 = Bauordner
    local -a pakete=()
    local paket
    while IFS= read -r paket; do
        [ -n "$paket" ] && pakete+=("$paket")
    done < <(flux_bau_pakete)
    printf 'Die Bau-Werkzeuge werden installiert: %s\n' "${pakete[*]}"
    mkdir -p "$1"
    if ! pkexec pacman -S --needed --noconfirm "${pakete[@]}"; then
        printf 'Die Bau-Werkzeuge konnten nicht installiert werden.\n'
        return 1
    fi
    return 0
}

# ── Abschluss ────────────────────────────────────────────────────────────────────
# Die Adresse kommt in die Merkerdatei — genau die eine Textzeile, die Horst beim
# nächsten Start liest (config::read_server_hint). Nie in config.json: die ist
# nutzerseitig und soll beim ersten Start nicht existieren.
merker_schreiben() {   # $1 = Adresse
    local datei adresse=${1%/}
    [ -n "$adresse" ] || return 0
    datei="$HOME/.local/share/horsti/.server_hint"
    mkdir -p "$(dirname "$datei")" 2>/dev/null || return 1
    if ! printf '%s\n' "$adresse" > "$datei"; then
        printf 'Die Adresse konnte nicht gemerkt werden: %s\n' "$datei"
        return 1
    fi
    printf 'Die Adresse %s ist gemerkt (%s).\n' "$adresse" "$datei"
    return 0
}

# Sagt, was eingerichtet ist — und was nicht: übersprungene Zweige, nicht erreichte
# Prüfungen und „installiert, aber nicht gestartet" (E15).
zusammenfassung() {
    local fehlend=() zeile
    printf '\nZusammenfassung:\n'
    case "$DIENST_ENTSCHEID" in
        schon_da)
            printf '   Engine:   auf Port %s antwortet schon ein Server — der wird benutzt.\n' "$(ziel_port)"
            printf '             Es wurde nichts installiert und nichts gestartet.\n' ;;
        paket_neu)
            printf '   Engine:   llama.cpp ist neu installiert (%s).\n' "${DIENST_PAKETE:-llama-cpp}"
            fehlend+=("Der Server ist installiert, aber nicht gestartet.") ;;
        paket_vorhanden)
            printf '   Engine:   llama.cpp war schon installiert (Paket llama-cpp) — dort wurde nichts getan.\n'
            fehlend+=("Der Server ist installiert, aber nicht gestartet.") ;;
        strata_neu)
            printf '   Engine:   Strata ist neu eingerichtet.\n' ;;
        strata_vorhanden)
            printf '   Engine:   Strata war schon eingerichtet — es wurde nichts heruntergeladen.\n' ;;
        fremd_benutzt)
            printf '   Engine:   %s ist schon da — nichts installiert, nichts gestartet, nichts verändert.\n' "$(engine_anzeige)" ;;
        fremd_ohne_adresse)
            printf '   Engine:   %s ist installiert, aber es antwortet kein Server.\n' "$(engine_anzeige)"
            fehlend+=("kein Server gestartet: Horst findet beim nächsten Start nichts") ;;
        fehlgeschlagen)
            printf '   Engine:   die Engine konnte nicht eingerichtet werden.\n'
            fehlend+=("keine Engine eingerichtet") ;;
        *)
            printf '   Engine:   es wurde keine Engine eingerichtet.\n'
            fehlend+=("keine Engine eingerichtet") ;;
    esac

    if [ -n "$SERVER_ADRESSE" ]; then
        printf '   Adresse:  %s\n' "$SERVER_ADRESSE"
    else
        printf '   Adresse:  keine — es wurde kein Server gefunden, der antwortet.\n'
        fehlend+=("keine Server-Adresse gemerkt; Horst findet beim nächsten Start keinen Server")
    fi

    case "$MODELL_QUELLE" in
        vorhanden)
            printf '   Modell:   %s liegt in %s\n' "$MODELL" "$MODELL_ORDNER" ;;
        katalog)
            printf '   Modell:   %s (%s) ist ausgewählt.\n' "$MODELL_BEZEICHNUNG" "$MODELL"
            fehlend+=("das ausgewählte Modell ist nicht heruntergeladen") ;;
        keins)
            printf '   Modell:   keins wurde genommen.\n'
            fehlend+=("kein Modell gewählt") ;;
        strata)
            printf '   Modell:   Strata wählt Modell und Quantisierung selbst.\n' ;;
        fremd)
            printf '   Modell:   %s verwaltet seine Modelle selbst — Ordner %s\n' "$(engine_anzeige)" "$MODELL_ORDNER" ;;
        *)
            printf '   Modell:   nach einem Modell wurde nicht gefragt.\n'
            fehlend+=("nach keinem Modell gefragt") ;;
    esac
    if [ "$VISION" = ja ]; then
        printf '   Bilder verstehen: ja — mit Zusatzmodell %s\n' "$MMPROJ"
        [ "$MODELL_QUELLE" = katalog ] &&
            fehlend+=("das Bild-Zusatzmodell ist nicht heruntergeladen")
    fi

    if [ "$BILD" = ja ]; then
        if [ "$BILD_ENTSCHEID" = eingerichtet ]; then
            printf '   Bild-Erzeugung: eingerichtet — Fassung %s, sd-cli %s, Modelle in %s.\n' \
                "$FLUX_FASSUNG" "$SD_CLI" "$(flux_modell_ordner)"
        elif [ "$BILD_ENTSCHEID" = ohne_umschalter ]; then
            printf '   Bild-Erzeugung: Modelle und sd-cli sind da, aber ohne Umschalter.\n'
            fehlend+=("kein Umschalter für $(engine_anzeige): Bilder müssen von Hand erzeugt werden")
        else
            printf '   Bild-Erzeugung: war angekündigt, ist aber nicht eingerichtet.\n'
            fehlend+=("Bild-Erzeugung nicht eingerichtet")
        fi
    else
        printf '   Bild-Erzeugung: nicht eingerichtet.\n'
    fi

    if [ "${#fehlend[@]}" -gt 0 ]; then
        printf '\n   Nicht eingerichtet:\n'
        for zeile in "${fehlend[@]}"; do
            printf '     - %s\n' "$zeile"
        done
    fi
    return 0
}

# ── Hauptlauf ────────────────────────────────────────────────────────────────────
# Die Reihenfolge des Entwurfs: erst die Engine, dann das Modell, dann die
# Bild-Erzeugung, am Ende Merkerdatei und Zusammenfassung. Der Endmarker der
# Fortschrittsdatei kommt über die EXIT-Angabe — der Balken im Installer-Fenster endet
# auch dann, wenn die Routine mitten drin abbricht.
einrichtung_hauptlauf() {
    local status=0
    DIENST_ENTSCHEID="" DIENST_PAKETE="" BILD_ENTSCHEID=""
    MODELL="" MODELL_BEZEICHNUNG="" MODELL_KONTEXT="" MODELL_QUELLE="" MODELL_ORDNER=""
    VISION="" MMPROJ="" KARTE="" KARTE_GEPRUEFT=""
    STARTBEFEHL="" SD_CLI="" UMSCHALTER="" FLUX_GESAMT_MB=0 FLUX_FEHLEND=()
    FLUX_PFAD_diffusion="" FLUX_PFAD_encoder="" FLUX_PFAD_mmproj="" FLUX_PFAD_vae=""
    FLUX_SCHRITTE=16 FLUX_MASSVIELE=16
    trap 'fortschritt_melden fertig 1 1' EXIT

    antworten_lesen
    if [ -z "$ENGINE" ]; then
        engine_nachfragen || {
            printf 'Es ist keine Engine entschieden — es wird nichts eingerichtet.\n'
            zusammenfassung
            return 1
        }
    fi
    case "$ENGINE" in
        llama) llama_einrichten || { zusammenfassung; return 1; } ;;
        strata) strata_einrichten || { zusammenfassung; return 1; } ;;
        ollama | lmstudio) fremde_einrichten || { zusammenfassung; return 1; } ;;
        *)
            printf 'Mit %s kann die Routine nichts anfangen — es wird nichts eingerichtet.\n' "$ENGINE"
            zusammenfassung
            return 1 ;;
    esac

    modell_einrichten || { zusammenfassung; return 1; }

    # Was auf dem Ziel-Port bedient, wird abgelesen, bevor die Bild-Erzeugung dazukommt:
    # der Umschalter braucht es, um denselben Server danach wieder anlaufen zu lassen.
    if ! fremde_engine "$ENGINE"; then
        startbefehl_ablesen "$(server_port)" ||
            printf 'Es wurde kein Server-Prozess auf Port %s gefunden — der Umschalter muss das Anlaufen dem Nutzer überlassen.\n' "$(server_port)"
    fi

    # Ein Misserfolg hier bricht nichts ab: Engine und Modell sind eingerichtet, und die
    # Zusammenfassung sagt, was bei der Bild-Erzeugung fehlt.
    bild_einrichten || status=1

    merker_schreiben "$SERVER_ADRESSE"
    zusammenfassung
    return $status
}

# Die Routine wird ausgeführt, nicht bloß eingelesen: die Übungsläufe lesen die Datei
# ein, um einzelne Funktionen für sich zu prüfen.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    einrichtung_hauptlauf
    exit $?
fi
