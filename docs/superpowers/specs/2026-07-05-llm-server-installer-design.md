# Deterministisches Installer-Skript für den lokalen KI-Server

## Kontext

Die bisherige Erstinstallation läuft über einen Agenten-Task: der Nutzer bekommt
Cloud-Zugang (Groq/OpenRouter), und die KI arbeitet die Anleitung
`lokalen-ki-server-installieren.md` Schritt für Schritt ab (Hardware erkennen,
llama.cpp kompilieren, Modell herunterladen, Server starten). Praxistests zeigten:

- OpenRouters Gratis-Kontingent (50 Anfragen/Tag) reicht nicht für den kompletten Task.
- Groqs `llama-3.3-70b-versatile` (1000 Anfragen/Tag) reicht ebenfalls nicht zuverlässig
  (Rate-Limit während des Tests erreicht) — und mitten im Task kann der Nutzer nicht auf
  OpenRouter oder ein anderes Modell wechseln.

Kein Cloud-Anbieter mit großzügigerem Gratis-Kontingent löst das Grundproblem: ein
mehrstufiger Agenten-Task mit vielen Werkzeug-Aufrufen verbraucht schlicht zu viele
Anfragen für ein Tageslimit. Die eigentliche Lösung: den Bootstrap-Vorgang komplett
deterministisch machen, ganz ohne LLM-Beteiligung — nach dem bewährten Muster von
`src/horsti_nvidia_setup.sh` (NVIDIA-Treiber/CUDA-Einrichtung, läuft schon heute
autark im Terminal, unabhängig von jedem KI-Kontingent).

## Ziel

Ein neues Bash-Skript richtet den lokalen KI-Server (llama.cpp + passendes Modell)
komplett selbstständig ein: Hardware erkennen, Abhängigkeiten installieren,
kompilieren, Modell laden, Server einmalig starten. Der Willkommens-Dialog bietet
dieses Skript künftig als **empfohlenen Erstweg** an — Cloud-Zugänge (Groq/OpenRouter)
bleiben als Option bestehen, sind aber nicht mehr der Standardpfad.

## Architektur

- Neues Skript `src/horsti_llm_server_setup.sh`, per `include_str!` in ein neues
  Modul `src/llm_server_setup.rs` eingebettet (Muster wie `src/nvidia.rs`).
- Wird bei jedem Start ins Datenverzeichnis geschrieben (`data_dir().join(...)`,
  Modus `0o755`), damit Skript-Updates bei neuen Horsti-Versionen ankommen.
- Die Terminal-Erkennungskette (`x-terminal-emulator` → `gnome-terminal` →
  `mate-terminal` → `xfce4-terminal` → `konsole`) aus `nvidia.rs` wird in eine
  gemeinsame Hilfsfunktion ausgelagert (z. B. `src/terminal_launch.rs` oder als
  freie Funktion in einem gemeinsamen Modul), damit beide Skripte (NVIDIA-Setup und
  LLM-Server-Setup) sie nutzen, statt sie zu duplizieren.

### Trigger-Fluss

- Welcome-Dialog (`electron/renderer/app.js`, `showWelcomeDialog`): Button
  „Nein — bitte mit mir einrichten" sendet künftig eine neue IPC-Nachricht
  `{ type: 'run_local_server_setup' }` statt `openSettingsPanel('groq')` zu öffnen.
- Backend (`src/ipc.rs`): neuer `ElectronMsg`-Fall, ruft
  `llm_server_setup::run_setup_in_terminal()` auf (analog zu
  `nvidia::run_setup_in_terminal()`).
- Skript startet sichtbar in einem Terminalfenster (Build dauert 10–30 Minuten,
  `sudo` fragt dort nach dem Passwort — komplett ohne API-Key, kein KI-Kontingent
  verbraucht).
- Die Chat-Bubble informiert kurz, dass ein Terminalfenster aufgegangen ist und
  meldet sich nicht weiter, bis der Nutzer selbst zurückkommt.
- **Keine Config-Datei-Änderung durch das Skript nötig:** `HorstConfig::default()`
  hat bereits `mode = "local"`, `local_api_base = "http://127.0.0.1:8080"`. Sobald
  der Server dort läuft, funktioniert Horsti beim nächsten Verbindungsversuch
  automatisch — außer der Nutzer hat zwischenzeitlich auf Cloud umgestellt (dafür
  gibt das Skript am Ende den Hinweis „Einstellungen → Lokal → Speichern" aus).
- Cloud-Anbieter (Groq/OpenRouter) bleiben im Einstellungs-Panel unverändert nutzbar
  — nur der Dialogtext wird umformuliert, sie sind nicht mehr der empfohlene Erstweg.

## Hardware-Erkennung & Modellauswahl

Gleicher Stil wie im NVIDIA-Skript (PCI-Vendor-IDs/`lspci`, keine externen Tools
vorausgesetzt):

- **NVIDIA** (`nvidia-smi` vorhanden) → CUDA-Build (`-DGGML_CUDA=ON`).
  VRAM: `nvidia-smi --query-gpu=memory.total --format=csv,noheader`.
- **AMD** (`lspci | grep -iE 'vga|3d' | grep -i amd`) → Vulkan-Build
  (`-DGGML_VULKAN=ON`, zusätzliche Pakete `libvulkan-dev glslang-tools`).
  VRAM: `/sys/class/drm/card*/device/mem_info_vram_total` (Bytes, vom
  AMDGPU-Kernel-Treiber ohne Zusatztools offengelegt).
- **Sonst** → CPU-Build (keine Backend-Flags). Tier-Entscheidung nach
  System-RAM (`/proc/meminfo`, `MemTotal`) statt VRAM.

Modell-Tabelle (fest im Skript hinterlegt, konkrete Download-URLs statt
`web_search` — Staffel entspricht der bestehenden Skill-Datei):

| Speicher (VRAM bzw. RAM bei CPU) | Modell | ca. Größe |
|---|---|---|
| ≥ 20 GB | Qwen3-30B-A3B (unsloth, UD-Q4_K_XL) | ~19 GB |
| 10–20 GB | Qwen3-14B (unsloth, UD-Q4_K_XL) | ~9 GB |
| 6–10 GB | Qwen3-8B (unsloth, UD-Q4_K_XL) | ~5 GB |
| < 6 GB | Qwen3-4B (unsloth, UD-Q4_K_XL) | ~2,5 GB |

- Vor dem Download: `df -h ~` gegen die Zielgröße geprüft, klarer Abbruch bei zu
  wenig Platz.
- Download per `curl -C -` (fortsetzbar) nach `~/modelle/`; bereits vorhandene
  Dateien werden übersprungen (idempotent wie das NVIDIA-Skript — bei erneutem
  Ausführen wird ein unterbrochener Download automatisch fortgesetzt, kein
  doppelter Download).
- Build: `git clone --depth 1 https://github.com/ggml-org/llama.cpp ~/llama.cpp`,
  bzw. `git pull`, falls das Verzeichnis schon existiert (nichts löschen oder
  überschreiben, was der Nutzer schon hat). `cmake --build build --config Release
  -j$(nproc)`.
- Danach: `~/bin/ki-server.sh` mit dem fertigen Start-Kommando anlegen — inkl.
  `--jinja` (zwingend, sonst keine Werkzeug-Aufrufe), `-ngl 999` nur bei
  GPU-Backend, **`-c 65536`** als Kontextfenster (verdoppelt gegenüber der alten
  Skill-Staffel von 32768), bei sehr wenig Speicher **`-c 32768`** als Fallback
  (verdoppelt gegenüber vorher 16384).
- **Kein Autostart-Eintrag.** `~/bin/ki-server.sh` ist rein manuell gedacht — das
  Skript registriert nirgends einen automatischen Start beim Systemstart (kein
  `~/.config/autostart/*.desktop`). Am Ende der Einrichtung wird der Server
  **einmalig gestartet**, damit sofort getestet werden kann; nach einem Neustart
  bleibt er aus, bis der Nutzer ihn selbst wieder startet.

## Fehlerbehandlung

- Kein `apt-get` (Nicht-Debian/Ubuntu/Mint) → klarer Abbruch mit Hinweis, wie im
  NVIDIA-Skript.
- Build-Fehler → Log-Pfad nennen (`$HOME/horsti-llm-server-setup.log`, gleiches
  `tee`-Muster wie im NVIDIA-Skript), abbrechen, Download/Server-Start nicht
  anfassen.
- Download unterbrochen → beim erneuten Ausführen automatisch fortgesetzt
  (`curl -C -`), kein doppelter Download.
- Server läuft bereits auf Port 8080 → Start überspringen, nur verifizieren
  (`curl http://127.0.0.1:8080/v1/models`), idempotent wie gehabt.
- Zu wenig Plattenplatz für das gewählte Modell → Abbruch vor dem Download mit
  klarer Meldung (benötigte vs. verfügbare Größe).

## Auswirkung auf Bestehendes

- `src/skills.rs`, `DEFAULT_KI_SERVER`: wird nicht gelöscht, aber umgeschrieben —
  verweist künftig direkt auf das Skript (Pfad im Datenverzeichnis), statt die
  Einrichtungsschritte manuell für den Agenten vorzuschreiben. Verhindert zwei
  parallel gepflegte, divergierende Anleitungen.
- Groq/OpenRouter-Code (`src/openrouter.rs`, `src/ipc.rs`, `src/api/client.rs`,
  Frontend-Promo-Boxen) bleibt unverändert funktionsfähig — nur der
  Willkommens-Dialog-Text wird umformuliert, Cloud ist nicht mehr der empfohlene
  Erstweg.
- `src/nvidia.rs`: Terminal-Start-Logik wird in eine gemeinsame Hilfsfunktion
  ausgelagert und von dort wiederverwendet, statt dupliziert.

## Kritische Dateien

- Neu: `src/llm_server_setup.rs`, `src/horsti_llm_server_setup.sh`
- Geändert: `src/nvidia.rs` (Terminal-Start-Logik ausgelagert), `src/ipc.rs`
  (neue IPC-Nachricht), `src/skills.rs` (`DEFAULT_KI_SERVER` umgeschrieben),
  `electron/renderer/app.js` (Welcome-Dialog-Button + -Text)
