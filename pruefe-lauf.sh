#!/usr/bin/env bash
# Prüft nach einem echten Horst-Lauf, ob die Änderungen an Kontext- und Denk-Steuerung
# tatsächlich greifen. Liest ausschließlich die Protokolle des Laufs — er fragt nichts
# bei der Engine nach und greift einem laufenden Task nicht ins Funken.
#
# Aufruf:  ./pruefe-lauf.sh [ordner]      Standard: aktueller Ordner
# Erwartet im Ordner:  sessions/horst_llm_delta.jsonl  (Notbehelf: horst_llm_recent.jsonl)
#                      sessions/facts.json
#
# Ausgang 0 = alles in Ordnung, 1 = mindestens ein Punkt auffällig.

set -u

ORDNER="${1:-$PWD}"
S="$ORDNER/sessions"
PROTOKOLL="$S/horst_llm_delta.jsonl"
if [ ! -f "$PROTOKOLL" ]; then
    PROTOKOLL="$S/horst_llm_recent.jsonl"
fi

fehlt() {
    echo "✗ keine Protokolle in $S — zuerst eine Aufgabe in diesem Ordner laufen lassen"
    exit 1
}
[ -d "$S" ] || fehlt
[ -f "$PROTOKOLL" ] || fehlt
command -v jq >/dev/null 2>&1 || { echo "✗ jq fehlt — ohne jq geht diese Prüfung nicht"; exit 1; }

ALARME=0
alarm() { ALARME=$((ALARME + 1)); echo "✗ $1"; }
ok() { echo "✓ $1"; }

echo "Lauf: $S"
echo "Runden im Protokoll: $(wc -l < "$PROTOKOLL") (das Protokoll fasst bei Größe zusammen — die ältesten Runden fehlen)"
echo

# ── 1. Nebenaufrufe dürfen nicht mitdenken ─────────────────────────────────────
# Nebenaufruf = Anfrage ohne Werkzeuge (Zusammenfassen, Fakten prüfen, Aufgabe
# einordnen, Abschluss bewerten, Duplikate zusammenziehen). Solche Aufrufe laufen
# mit Stufe off, lokal als reasoning_effort "none" und ohne Denkzeichen.
NEBEN=$(jq -s '[.[] | select((.request.tools // []) | length == 0)
    | select(.request.reasoning_effort != null)] | length' "$PROTOKOLL")
NEBEN_MIT_DENKEN=$(jq -s '[.[] | select((.request.tools // []) | length == 0)
    | select(.request.reasoning_effort != null)
    | select(((.response.reasoning_chars // 0) > 0) or ((.request.reasoning_effort // "") != "none"))] | length' "$PROTOKOLL")
ZEIT_NEBEN=$(jq -s '[.[] | select((.request.tools // []) | length == 0) | (.response.elapsed_ms // 0)] | add // 0' "$PROTOKOLL")
HAUPT_ZEIT=$(jq -s '[.[] | select((.request.tools // []) | length > 0) | (.response.elapsed_ms // 0)] | add // 0' "$PROTOKOLL")

if [ "$NEBEN" -eq 0 ]; then
    echo "· Nebenaufrufe: keine im Protokoll (nichts zu prüfen)"
elif [ "$NEBEN_MIT_DENKEN" -eq 0 ]; then
    ok "Nebenaufrufe: $NEBEN Stück, alle ohne eigenes Denken ($((ZEIT_NEBEN / 1000)) s insgesamt, Haupt-Runden $((HAUPT_ZEIT / 1000)) s)"
else
    alarm "Nebenaufrufe: $NEBEN_MIT_DENKEN von $NEBEN denken noch mit"
    jq -sr '.[] | select((.request.tools // []) | length == 0)
        | select(.request.reasoning_effort != null)
        | select(((.response.reasoning_chars // 0) > 0) or ((.request.reasoning_effort // "") != "none"))
        | "    um \(.timestamp_unix_ms / 1000 | floor | strftime("%H:%M:%S")): Stufe \(.request.reasoning_effort // "?"), \(.response.reasoning_chars // 0) Denkzeichen, \((.response.elapsed_ms // 0) / 1000 | floor) s"' "$PROTOKOLL"
fi

# ── 2. Fakten-Kappen ───────────────────────────────────────────────────────────
MAX_FAKTEN=120
MAX_PRO_KATEGORIE=25
MAX_ENTSCHEIDUNG=12
if [ -f "$S/facts.json" ]; then
    ANZAHL=$(jq -r '.facts | length' "$S/facts.json")
    ZEICHEN=$(jq -r '[.facts[].text | length] | add // 0' "$S/facts.json")
    UEBER_KATEGORIE=$(jq -r '[.facts | group_by(.category)[] | select(length > '"$MAX_PRO_KATEGORIE"') | "\(.[0].category): \(length)"] | join(", ")' "$S/facts.json")
    ENTSCHEIDUNG=$(jq -r '[.facts[] | select(.category == "Entscheidung")] | length' "$S/facts.json")

    if [ "$ANZAHL" -le "$MAX_FAKTEN" ]; then
        ok "Fakten: $ANZAHL Stück ($ZEICHEN Zeichen), Kappe $MAX_FAKTEN"
    else
        alarm "Fakten: $ANZAHL Stück über der Kappe von $MAX_FAKTEN ($ZEICHEN Zeichen)"
    fi
    if [ -n "$UEBER_KATEGORIE" ]; then
        alarm "Fakten-Kategorie über $MAX_PRO_KATEGORIE: $UEBER_KATEGORIE"
    else
        ok "Fakten nach Kategorie: keine über $MAX_PRO_KATEGORIE"
    fi
    if [ "$ENTSCHEIDUNG" -le "$MAX_ENTSCHEIDUNG" ]; then
        ok "Denk-Sätze (Entscheidung): $ENTSCHEIDUNG, Kappe $MAX_ENTSCHEIDUNG"
    else
        alarm "Denk-Sätze (Entscheidung): $ENTSCHEIDUNG über der Kappe von $MAX_ENTSCHEIDUNG"
    fi
else
    echo "· facts.json fehlt — Fakten-Erfassung lief in diesem Lauf offenbar nicht"
fi

# ── 3. Kontextdeckel für Werkzeug-Ergebnisse ──────────────────────────────────
# Voll dürfen nur die letzten VOLLE_WERKZEUG_ERGEBNISSE bleiben; ältere tragen die
# Kürzungsnotiz. Geprüft wird die größte protokollierte Anfrage.
VOLLE=12
ARBEIT=$(mktemp)
trap 'rm -f "$ARBEIT"' EXIT
jq -s 'map(select((.request.messages // []) | length > 20))
      | if length == 0 then {} else max_by(.request.messages | length) end' \
   "$PROTOKOLL" > "$ARBEIT" 2>/dev/null
if ! jq -e 'has("request")' "$ARBEIT" >/dev/null 2>&1; then
    echo "· keine große Anfrage im Protokoll — Kontextdeckel nicht prüfbar"
else
    ZEICHEN_ANFRAGE=$(jq -r '[.request.messages[] | ((.content // "" | tostring) + ((.tool_calls // []) | tostring))] | map(length) | add' "$ARBEIT")
    TOKENS=$(jq -r '.response.prompt_tokens // 0' "$ARBEIT")
    ERGEBNISSE=$(jq -r '[.request.messages[] | select(.role == "tool")] | length' "$ARBEIT")
    GEKUERZT=$(jq -r '[.request.messages[] | select(.role == "tool") | (.content // "" | tostring) | select(test("älteres Werkzeug-Ergebnis"))] | length' "$ARBEIT")
    MAX_TOKENS=$(jq -sr 'map(.response.prompt_tokens // 0) | max // 0' "$PROTOKOLL")
ERGEBNISSE=$(jq -sr 'map([.request.messages[]? | select(.role == "tool")] | length) | max // 0' "$PROTOKOLL")
GEKUERZT=$(jq -sr 'map([.request.messages[]? | select(.role == "tool") | (.content // "" | tostring)
        | select(test("älteres Werkzeug"))] | length) | max // 0' "$PROTOKOLL")
LANG=$(jq -sr 'map([.request.messages[]? | select(.role == "tool") | ((.content // "" | tostring) | length)
        | select(. > 1200)] | length) | max // 0' "$PROTOKOLL")

if [ "$ERGEBNISSE" -le "$VOLLE" ]; then
    ok "Werkzeug-Ergebnisse: höchstens $ERGEBNISSE pro Runde (Grenze $VOLLE, Kürzung nicht nötig)"
elif [ "$LANG" -eq 0 ]; then
    ok "Werkzeug-Ergebnisse: $ERGEBNISSE pro Runde, aber keines lang genug zum Kürzen"
elif [ "$GEKUERZT" -gt 0 ]; then
    ok "Werkzeug-Ergebnisse: höchste Runde $ERGEBNISSE, davon $GEKUERZT als Rumpf gekürzt ($LANG lange Ergebnisse)"
else
    alarm "Werkzeug-Ergebnisse: $ERGEBNISSE pro Runde mit $LANG langen Ergebnissen, aber keins gekürzt — der Deckel greift nicht"
fi
if [ "$MAX_TOKENS" -gt 0 ] && [ "$MAX_TOKENS" -lt 120000 ]; then
    ok "größte Runde: $MAX_TOKENS Prompt-Tokens"
else
    alarm "größte Runde: $MAX_TOKENS Prompt-Tokens — der Kontext läuft wieder voll"
fi

# ── 3b. Alte Werkzeug-AUFRUFE entkleidet (Regel D) ────────────────────────────
# Ein write_file/append übergibt eine ganze Datei. Ältere Aufrufe (alle außer den
# letzten VOLLE) dürfen nur noch mit Kennzeichenfeld, Zielpfad und Abrissen mitgehen.
AUFFRUEFE=$(jq -sr 'map([.request.messages[]? | select(.tool_calls? != null)] | length) | max // 0' "$PROTOKOLL")
ENTKLEIDET=$(jq -sr 'map([.request.messages[]? | .tool_calls[]?
        | select((.function.arguments // "" | tostring) | test("_gekuerzt"))] | length) | max // 0' "$PROTOKOLL")
ARGUMENT_ZEICHEN=$(jq -sr 'map([.request.messages[]? | .tool_calls[]?
        | ((.function.arguments // "" | tostring) | length)] | add // 0) | max // 0' "$PROTOKOLL")
if [ "$AUFFRUEFE" -le "$VOLLE" ]; then
    echo "· Werkzeug-Aufrufe: höchstens $AUFFRUEFE pro Runde (Grenze $VOLLE, Entkleiden nicht nötig)"
elif [ "$ENTKLEIDET" -gt 0 ]; then
    ok "Werkzeug-Aufrufe: höchste Runde $AUFFRUEFE, davon $ENTKLEIDET entkleidet ($ARGUMENT_ZEICHEN Zeichen Argumente in der größten Runde)"
else
    alarm "Werkzeug-Aufrufe: $AUFFRUEFE pro Runde, aber kein einziger entkleidet — Regel D greift nicht ($ARGUMENT_ZEICHEN Zeichen Argumente)"
fi

# ── 3c. Präfix-Cache der Engine ───────────────────────────────────────────────
# Ab welcher Promptgröße diese Engine nicht mehr cacht, ist gemessen (16.12.2026:
# cached_tokens 0 bei 240.000, 7.211 von 7.967 bei 8.000 Tokens). Unterhalb von
# 60.000 Tokens darf gecacht werden.
CACHED=$(jq -sr 'map(.response.cached_tokens // 0) | max // 0' "$PROTOKOLL")
if [ "$MAX_TOKENS" -lt 60000 ]; then
    if [ "$CACHED" -gt 0 ]; then
        ok "Präfix-Cache: größte gecachte Runde $CACHED Tokens von $MAX_TOKENS"
    else
        echo "· Präfix-Cache: in keiner Runde gecacht ($MAX_TOKENS Prompt-Tokens)"
    fi
fi
fi

# ── 4. Denk-Stufe: gesetzt und über den Lauf hinweg haltbar ───────────────────
STUFEN=$(jq -sr '[.[] | select((.request.tools // []) | length > 0) | .request.reasoning_effort // "?"] | unique | join(", ")' "$PROTOKOLL")
if [ -z "$STUFEN" ]; then
    echo "· keine Haupt-Runden im Protokoll — Stufe nicht prüfbar"
else
    ok "Denk-Stufe der Haupt-Runden: $STUFEN (mehrere Werte = die Umstellung hat den laufenden Task erreicht)"
fi

echo
# ── 5. Einsprüche ─────────────────────────────────────────────────────────────
# Ein Einspruch wird als echter user-Turn eingesetzt. Seit 0.1.273 trägt derselbe Turn
# die Nachfrage nach der Änderung am nächsten Schritt — ohne sie arbeitete das Modell
# seinen Plan einfach weiter (gemessen: vier Einsprüche, danach 49 Runden am alten Plan).
EINSPRUCHE=$(jq -sr 'map([.request.messages[]? | select(.role == "user")
        | (.content // "" | tostring) | select(test("EINSPRUCH DES NUTZERS"))] | length) | max // 0' "$PROTOKOLL")
MIT_NACHFRAGE=$(jq -sr 'map([.request.messages[]? | select(.role == "user")
        | (.content // "" | tostring) | select(test("Was ändert dieser Satz an deinem nächsten Schritt"))] | length) | max // 0' "$PROTOKOLL")
if [ "$EINSPRUCHE" -eq 0 ]; then
    echo "· Einsprüche: keiner im Protokoll — nichts zu prüfen"
elif [ "$MIT_NACHFRAGE" -eq "$EINSPRUCHE" ]; then
    ok "Einsprüche: $EINSPRUCHE im Verlauf, jeder mit der Änderungs-Nachfrage am eigenen Turn"
else
    alarm "Einsprüche: $EINSPRUCHE im Verlauf, aber nur $MIT_NACHFRAGE mit Änderungs-Nachfrage"
fi

echo
if [ "$ALARME" -eq 0 ]; then
    echo "Ergebnis: alles in Ordnung."
else
    echo "Ergebnis: $ALARME Punkt(e) auffällig."
fi
if [ "$ALARME" -eq 0 ]; then
    exit 0
fi
exit 1
