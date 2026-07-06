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
Die genaue Download-URL per web_search ermitteln (z.B. "unsloth Qwen3-14B
GGUF huggingface"), dann mit wget nach ~/modelle/ laden. Vorher Plattenplatz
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
