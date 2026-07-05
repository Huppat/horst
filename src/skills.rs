//! Mini-Skill-System: Anleitungen, die NUR BEI BEDARF in den Kontext geladen werden.
//!
//! Markdown-Dateien in ~/.local/share/horst/skills/ — im System-Prompt steht dauerhaft
//! nur die Namensliste (eine Zeile), den Volltext holt das Modell über das Werkzeug
//! `lies_anleitung`. Der Nutzer kann die Dateien frei editieren und eigene dazulegen;
//! Horst legt nur fehlende Standard-Anleitungen an und überschreibt nie.

use std::path::PathBuf;
use tracing::info;

/// Zeichen-Obergrenze pro Anleitung (schützt den Kontext vor versehentlichen Monstern).
const SKILL_MAX_CHARS: usize = 8_000;

fn skills_dir() -> PathBuf {
    crate::config::data_dir().join("skills")
}

/// Die mitgelieferte Plan-Anleitung — die abgespeckte Essenz eines
/// "Implementierungsplan schreiben"-Workflows, zugeschnitten auf Horsts Werkzeuge.
const DEFAULT_PLANEN: &str = "\
# Anleitung: Große Aufgaben planen

Bei Aufgaben mit mehreren Dateien oder vielen Schritten:

1. Schreibe ZUERST eine Datei `plan.md` in den Projektordner mit:
   - **Ziel:** Ein Satz — was soll am Ende funktionieren?
   - **Schritte:** 2–8 nummerierte Schritte. Pro Schritt: welche Datei(en) angelegt
     oder geändert werden und mit welchem Befehl du prüfst, dass der Schritt
     funktioniert (ausführen, kompilieren, Testlauf).
2. Übernimm die Schritte mit setze_plan (gleiche Reihenfolge).
3. Arbeite Schritt für Schritt: erst die Dateien, dann SOFORT den Prüf-Befehl aus
   dem Plan ausführen. Fehler beheben, bevor du weitergehst.
4. Nach jedem erledigten Schritt: in plan.md ein \u{2714} vor den Schritt setzen
   (edit_file) und setze_plan mit dem nächsten aktueller_schritt aufrufen.
5. Am Ende: alle Prüf-Befehle noch einmal laufen lassen und dem Nutzer kurz melden,
   was entstanden ist.

Regeln:
- Kein Schritt ohne Prüf-Befehl.
- Wirkt ein Schritt zu groß, teile ihn in kleinere.
- plan.md ist die Wahrheit — bei Abweichungen zuerst plan.md anpassen.

## Wiederaufnahme nach Unterbrechung
Fragt der Nutzer \"Wo waren wir?\" oder wirkt der Kontext lückenhaft (z.B. nach
einer Verlaufs-Verdichtung): zuerst prüfen, ob im Projektordner eine plan.md
existiert (list_dir/read_file). Die ✔-Markierungen darin zeigen den echten
Stand — darauf stützen, statt zu raten oder den Nutzer alles neu erklären zu
lassen.
";

/// Verdichtet aus Claude Codes "systematic-debugging"-Skill: Ursache finden, statt
/// wild herumzuprobieren — zugeschnitten auf Horstis Werkzeuge (run_shell, read_file).
const DEFAULT_DEBUG: &str = "\
# Anleitung: Fehler systematisch beheben

Bevor du einen Fix versuchst: verstehe die Ursache. Wildes Herumprobieren
verschwendet Zeit und verdeckt oft das eigentliche Problem.

1. Fehlermeldung GANZ lesen (komplette run_shell-Ausgabe, nicht nur die letzte
   Zeile) — Exit-Code, Dateipfade, Zeilennummern geben oft die Lösung direkt vor.
2. Reproduzieren: den fehlschlagenden Befehl gezielt einzeln wiederholen. Tritt
   der Fehler nicht zuverlässig auf, erst mehr Informationen sammeln (Logs mit
   journalctl, Konfigurationsdatei mit read_file ansehen), nicht raten.
3. Kürzlich Geändertes prüfen: welches Paket wurde zuletzt installiert/aktualisiert
   (dpkg -l, apt list --installed), welche Datei zuletzt bearbeitet?
4. Rückwärts von Symptom zu Ursache: wo genau entsteht der falsche Wert/Zustand
   zuerst? Bei mehrstufigen Abläufen (Skript ruft Programm ruft Dienst) an jeder
   Stelle prüfen, bis die Quelle gefunden ist — nicht am Symptom selbst herumfixen.
5. EINE Hypothese aufstellen (\"Ich glaube X ist die Ursache, weil Y\"), mit der
   kleinstmöglichen Änderung testen, Ergebnis prüfen. Falsch? Neue Hypothese,
   nicht einfach draufpatchen.

Wenn 3 Fixversuche nichts gebracht haben: nicht einen vierten versuchen, sondern
dem Nutzer das Muster schildern und fragen, ob ein grundsätzlich anderer Ansatz
sinnvoller ist (z.B. Paket neu installieren statt weiter zu reparieren).
";

/// Verdichtet aus Claude Codes "verification-before-completion"-Skill: keine
/// Erfolgsmeldung ohne frischen Beleg — für ALLE Abschlussmeldungen, nicht nur Code
/// (die write_file/edit_file-Regel deckt schon den Code-Fall separat ab).
const DEFAULT_VERIFY: &str = "\
# Anleitung: Vor \"fertig\" melden prüfen

Eine Erfolgsmeldung ohne frischen Beleg ist keine Abkürzung, sondern schlicht
falsch. Vor JEDER Aussage wie \"installiert\", \"behoben\", \"eingerichtet\":

1. Welcher Befehl/Test würde das beweisen? (z.B. --version, systemctl status,
   das ursprüngliche Problem gezielt nochmal auslösen)
2. Den Befehl JETZT ausführen — nicht \"sollte jetzt klappen\" annehmen.
3. Die volle Ausgabe lesen, nicht nur den Exit-Code.
4. Bestätigt die Ausgabe die Behauptung? Nein → ehrlich den echten Stand melden
   und weiterarbeiten. Ja → die Meldung MIT dem Beleg formulieren.

Reicht NICHT als Beleg: \"apt sagt erfolgreich\" (Paket kann trotzdem kaputt
sein), \"Datei gespeichert\" (Dienst hat die neue Config noch nicht geladen),
\"sollte funktionieren\", ein früherer Testlauf.

Typische Fälle bei Horsti:
- Software installiert → starten oder --version prüfen
- Konfiguration geändert → Dienst neu laden/testen (z.B. systemctl restart),
  dann die Wirkung prüfen
- Fehler behoben → das ursprüngliche Symptom gezielt nochmal auslösen
";

/// Die mitgelieferte Anleitung zum Einrichten eines lokalen KI-Servers — der
/// wichtigste Erst-Task für neue Nutzer, die explizit llama.cpp selbst wollen.
/// Für die meisten Nutzer sind fertige Programme (Ollama, LM Studio) der einfachere
/// Weg (siehe Willkommens-Dialog/Einstellungen) — diese Anleitung ist für alle, die
/// ausdrücklich \"richte mir llama.cpp ein\" sagen oder volle Kontrolle wollen.
const DEFAULT_KI_SERVER: &str = "\
# Anleitung: Lokalen KI-Server installieren (llama.cpp)

Nutze diese Anleitung, wenn der Nutzer AUSDRÜCKLICH llama.cpp will — für alle
anderen sind fertige Programme (Ollama, LM Studio, siehe Einstellungen) der
einfachere Weg. Ablauf: Hardware prüfen → Abhängigkeiten → kompilieren → Modell
laden → starten → Horsti umstellen. Informiere den Nutzer VORHER über Dauer
(10–30 Minuten Kompilieren) und Speicherbedarf (Modell 3–20 GB).

## 1. Hardware erkennen
- `nvidia-smi` funktioniert → NVIDIA-GPU: CUDA-Build. Prüfe auch `nvcc --version`;
  fehlt nvcc, installiere `nvidia-cuda-toolkit`.
- Sonst AMD-GPU (`lspci | grep -iE 'vga|3d'` zeigt AMD) → Vulkan-Build:
  Pakete `libvulkan-dev glslang-tools` nötig.
- Sonst → CPU-Build (langsamer, aber funktioniert).
- GPU-Speicher merken: `nvidia-smi --query-gpu=memory.total --format=csv,noheader`
- Freien Plattenplatz prüfen: `df -h ~`

## 2. Abhängigkeiten
sudo apt install -y build-essential cmake git libcurl4-openssl-dev

## 3. Kompilieren
git clone --depth 1 https://github.com/ggml-org/llama.cpp ~/llama.cpp
cd ~/llama.cpp
- NVIDIA: cmake -B build -DGGML_CUDA=ON
- AMD:    cmake -B build -DGGML_VULKAN=ON
- CPU:    cmake -B build
cmake --build build --config Release -j$(nproc)
Das dauert lange (bei CUDA 15–30 Minuten) — als Hintergrund-Task laufen lassen
und zwischendurch den Nutzer informieren. Ergebnis: ~/llama.cpp/build/bin/llama-server

## 4. Modell wählen (MUSS tool-fähig sein — sonst kann Horsti nicht arbeiten)
Staffel nach GPU-Speicher:
- ab 20 GB VRAM: Qwen3-30B-A3B (~19 GB Download)
- 10–20 GB:      Qwen3-14B (~9 GB)
- 6–10 GB:       Qwen3-8B (~5 GB)
- darunter/CPU:  Qwen3-4B (~2,5 GB)
Prüfe zuerst per web_search, ob es die passende Größe in einer NEUEREN
Qwen-Generation gibt — dann die nehmen.

Quelle auf huggingface.co, in dieser Reihenfolge:
1. BEVORZUGT das unsloth-Repo: `unsloth/<Modell>-GGUF` — Datei-Variante
   `UD-Q4_K_XL`, falls nicht vorhanden `Q4_K_M`. (unsloth pflegt reparierte
   Chat-Templates — wichtig für zuverlässige Werkzeug-Aufrufe.)
2. FALLBACK mradermacher: `mradermacher/<Modell>-GGUF` bzw. `-i1-GGUF`,
   Datei-Variante `i1-Q4_K_M` oder `Q4_K_M`.
Die genaue Download-URL per web_search ermitteln (z.B. \"unsloth Qwen3-14B
GGUF huggingface\"), dann mit wget nach ~/modelle/ laden. Vorher Plattenplatz
gegen die Dateigröße prüfen (df -h ~).

## 5. Server starten
~/llama.cpp/build/bin/llama-server -m ~/modelle/<datei>.gguf --jinja -ngl 999 -c 32768 --host 127.0.0.1 --port 8080
- WICHTIG: `--jinja` NIEMALS weglassen — ohne dieses Flag funktionieren keine
  Werkzeug-Aufrufe und Horsti ist mit dem Server unbrauchbar.
- `-ngl 999` nur mit GPU (lädt alle Schichten in den GPU-Speicher); bei CPU weglassen.
- `-c 32768` = Kontextfenster; bei wenig Speicher 16384 nehmen.
Test: `curl http://127.0.0.1:8080/v1/models` muss den Modellnamen liefern.

## 6. Horsti umstellen
Sage dem Nutzer: Einstellungen (Zahnrad) → Reiter »Lokal« → Adresse
http://127.0.0.1:8080 → Speichern. Ab jetzt läuft Horsti kostenlos und offline.

## 7. Optional: Autostart
Startskript ~/bin/ki-server.sh mit dem Startbefehl anlegen (chmod +x) und in die
Autostart-Programme der Desktop-Umgebung eintragen.

Regeln:
- Vor jedem großen Download/Build den Nutzer mit Dauer und Größe informieren.
- Bei Build-Fehlern: Log lesen, fehlende Pakete gezielt nachinstallieren, neu bauen.
- Nichts löschen oder überschreiben, was der Nutzer schon hat (~/llama.cpp vorher prüfen).
";

/// Legt den Skill-Ordner und fehlende Standard-Anleitungen an. Vorhandene Dateien
/// werden NIE überschrieben — Nutzer-Änderungen bleiben erhalten.
pub fn ensure_default_skills() {
    let dir = skills_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        info!("Skill-Ordner konnte nicht angelegt werden: {e}");
        return;
    }
    for (file, content) in [
        ("planen.md", DEFAULT_PLANEN),
        ("lokalen-ki-server-installieren.md", DEFAULT_KI_SERVER),
        ("fehler-systematisch-beheben.md", DEFAULT_DEBUG),
        ("vor-fertig-melden-pruefen.md", DEFAULT_VERIFY),
    ] {
        let path = dir.join(file);
        if !path.exists() {
            if std::fs::write(&path, content).is_ok() {
                info!("Standard-Anleitung angelegt: {}", path.display());
            }
        }
    }
}

/// Namen aller verfügbaren Anleitungen (Dateistämme der .md-Dateien, sortiert).
pub fn list_skills() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(skills_dir())
        .map(|entries| {
            entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
                .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Liest eine Anleitung. Der Name wird streng geprüft (kein Pfad-Ausbruch möglich).
pub fn read_skill(name: &str) -> Option<String> {
    let name = name.trim().trim_end_matches(".md");
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let content = std::fs::read_to_string(skills_dir().join(format!("{name}.md"))).ok()?;
    Some(content.chars().take(SKILL_MAX_CHARS).collect())
}
