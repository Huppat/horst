# Installationsroutine für Arch — Umsetzungsplan

> **Für ausführende Agenten:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development (empfohlen) oder superpowers:executing-plans. Jeder Schritt ist eine einzelne, prüfbare Handlung (`- [ ]`).

**Ziel:** Der Doppelklick-Installer richtet auf einer frischen Arch-Installation alles ein, was fehlt — Engine, Modell, Bild-Erzeugung — und zwar sichtbar in seinem eigenen Fenster mit Klickboxen.

**Architektur:** Der Qt-Stub (`installer/horst-installer.cpp`) bekommt nach dem Knopf „Installieren" eine zweite Seite, auf der nachgesehen und angehakt wird. Seine Antworten schreibt er in eine Antworten-Datei. Nach `pacman -U` übergibt er an die neue Einrichtungsroutine `src/horsti_einrichtung.sh`, die in einem echten Terminalfenster läuft, die Antworten liest und die Zweige abarbeitet. llama.cpp kommt als Arch-Paket, Strata übergibt an seinen eigenen Installer.

**Technik:** Rust (Backend), C++/Qt6 (Installer-Fenster), Bash (Einrichtungsroutine), electron-builder/fpm (Paket).

**Entwurf:** `docs/superpowers/specs/2026-11-08-installationsroutine-arch-design.md` — dieser Plan setzt ihn um; beide werden zusammen gelesen.

## Global constraints

- Zielsystem ist eine **nagelneue, leere Arch-Installation** (E11). Was auf einem eingerichteten Rechner läuft, ist für die Umsetzung ohne Bedeutung.
- **Genau eine** Engine (E13). Läuft auf dem Ziel-Port schon ein Server, wird **der** benutzt; die neue Engine wird nur installiert, nicht gestartet (E15).
- **Ports werden nicht verstellt** (E16). Ein Fund, der nicht läuft, wird **dem Nutzer gefragt**.
- **Kein Einbettungs-Server, keine Einbettungs-Warnung** (E17).
- llama.cpp **nur als Paket** `llama-cpp` plus Backend-Paket `ggml-cuda` / `ggml-vulkan` / `ggml-hip` (E18). Kein `cmake`-Selbstbau der Engine.
- **Neue Datei** `src/horsti_einrichtung.sh`; `src/horsti_llm_server_setup.sh` bleibt unverändert liegen (E19).
- **Keine Unit-Tests** (Projektkonvention). Verifiziert wird mit `cargo check`, `bash -n`, `cmake --build` und dem echten Ablauf in der Übungsumgebung — nicht mit Testframeworks.
- **`cargo check` statt Release-Bau**, solange nicht verpackt wird.
- Bau-Parallelität **maximal 7**, nur beim Bauen, nie beim Ausführen: `cmake --build installer/build --parallel 7`.
- **Version pro Task**, in `Cargo.toml` **und** `electron/package.json` — beide müssen gleich sein, sonst bricht `build-installer-arch.sh:46-54`. Startpunkt dieses Plans: 0.1.251 → Task 1 auf 0.1.252, jeder weitere Task eine Nummer höher.
- **Kein Commit ohne ausdrücklichen Auftrag** des Nutzers. Die Tasks enden deshalb mit „Version hoch", nicht mit „Commit".
- Bild-Ausgabe **immer** `~/Bilder/KI/flux`, nie in einen Modellordner.
- **Kein Durchsuchen des Dateisystems.** Ordner werden gefragt, nicht gesucht (E10).
- Alle Texte im Fenster auf Deutsch.

## Prüfschwerpunkte

Diese Fälle werden von keinem Task-Test von selbst erfasst, sind aber genau die, die einen Anfänger treffen:

1. **Karte ohne `compute_cap` oder ganz ohne Karte** — das Fenster darf nicht abstürzen und nicht raten; es fragt nach (O12). → Task 4 Schritt 1 (`karteUnbekannt`) und Task 8 Schritt 2 (Nachfrage).
2. **Kein Terminalprogramm auf nackter Arch** — die Routine darf nicht still verschwinden; sie meldet es im Fenster. → Task 11 Schritt 3.
3. **8080 belegt von etwas, das kein Server ist** — nicht auf einen anderen Port ausweichen, sondern fragen (E16). → Task 8 Schritt 1.
4. **`config.json` schreiben zerstört `is_first_run()`** — der Willkommensdialog erschiene nie. → Task 11 Schritt 4 (`config.json` darf durch den Lauf nicht entstehen).
5. **Abbruch mitten im Download oder nach Signaturfehler** — kein halb eingerichtetes System zurücklassen (O9). → Task 9 Schritt 2.

---

## Task 1 — Merkerdatei und Sonde auf der richtigen Adresse

**Dateien:**
- Ändern: `src/config.rs` (nach `mark_welcome_shown()`, Zeile 133-136)
- Ändern: `src/ipc.rs:365-385` (Erststart-Sonde)
- Ändern: `src/main.rs:70-82` (Adressreihenfolge)
- Ändern: `Cargo.toml`, `electron/package.json` (0.1.251 → 0.1.252)

**Schnittstellen:**
- Erzeugt: `config::server_hint_path() -> PathBuf`, `config::write_server_hint(base: &str)`, `config::read_server_hint() -> Option<String>`
- Verbraucht: `AppConfig.local_api_base` (`src/config.rs:160`), `config::data_dir()`

- [ ] **Schritt 1:** Drei Funktionen in `src/config.rs` ergänzen. Pfad: `data_dir().join(".server_hint")`. `write_server_hint` schreibt den reinen Text der Adresse, `read_server_hint` gibt `None` zurück, wenn die Datei fehlt oder leer ist.
- [ ] **Schritt 2:** In `src/main.rs` die Reihenfolge auf **Reihenfolge `HORST_API_BASE` → `local_api_base` aus `config.json` → Merkerdatei → `http://127.0.0.1:8080`** ändern. Die Merkerdatei gewinnt nur, wenn `config.json` nichts hergibt — eine später in der Oberfläche geänderte Adresse muss gewinnen.
- [ ] **Schritt 3:** In `src/ipc.rs` die fest geschriebene Sonde `http://127.0.0.1:8080/v1/models` (Zeile 376) auf dieselbe aufgelöste Adresse umstellen.
- [ ] **Schritt 4:** Prüfen: `cargo check` — erwartet: kein Fehler. Zusätzlich manuell: `.server_hint` mit `http://127.0.0.1:1234` in den Datenordner schreiben, Backend starten, im Log die Adresse 1234 erscheinen sehen.
- [ ] **Schritt 5:** Version in `Cargo.toml` und `electron/package.json` auf 0.1.252.

---

## Task 2 — Neue Einrichtungsdatei und ihr Startweg

**Dateien:**
- Neu: `src/horsti_einrichtung.sh`
- Neu: `src/einrichtung.rs`
- Ändern: `src/main.rs` (Modul + Vorzeichen `--einrichtung`)
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.253)

**Schnittstellen:**
- Erzeugt: `einrichtung::ensure_script() -> PathBuf`, `einrichtung::run_in_terminal() -> Result<(), String>`
- Verbraucht: `crate::terminal_launch::run_script_in_terminal(script: &Path) -> Result<u32, String>` (`src/terminal_launch.rs:12`)

- [ ] **Schritt 1:** `src/einrichtung.rs` als Spiegelbild von `src/llm_server_setup.rs` (34 Zeilen) anlegen: `const EINRICHTUNG_SCRIPT: &str = include_str!("horsti_einrichtung.sh");`, dieselben drei Funktionen, Zielpfad `data_dir().join("horsti_einrichtung.sh")`, Modus `0o755`.
- [ ] **Schritt 2:** `src/horsti_einrichtung.sh` als Hülle anlegen: `#!/usr/bin/env bash`, `set -euo pipefail`, Titelblock, und eine Funktion `antworten_datei()` die `"$HOME/.local/share/horsti/einrichtung-antworten.txt"` zurückgibt. Noch keine Stufen.
- [ ] **Schritt 3:** In `src/main.rs` **vor** dem Server-Start die Vorzeichenprüfung: enthält `std::env::args()` das Argument `--einrichtung`, wird `einrichtung::run_in_terminal()` aufgerufen und das Programm beendet sich mit dessen Rückgabewert — ohne WebSocket, ohne UI.
- [ ] **Schritt 4:** Prüfen: `cargo check` (kein Fehler) und `bash -n src/horsti_einrichtung.sh` (kein Fehler). Danach `cargo run -- --einrichtung` erwarten: ein Terminalfenster mit dem Skript öffnet sich und endet sauber.
- [ ] **Schritt 5:** Version auf 0.1.253.

---

## Task 3 — Antworten-Datei: Format und Leser

**Dateien:**
- Ändern: `src/horsti_einrichtung.sh` (Funktion `antworten_lesen`)
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.254)

**Schnittstellen:**
- Erzeugt: Shell-Variablen `ENGINE` (`strata` | `llama` | leer), `BILD` (`ja` | `nein`), `ORDNER_MODUS` (`standard` | `eigen`), `ORDNER` (Pfad oder leer), `FLUX_FASSUNG` (`voll` | `klein` | leer)
- Dateiformat, eine Zeile je Schlüssel: `engine=`, `bild_erzeugung=`, `ordner_modus=`, `ordner=`, `flux_fassung=`

- [ ] **Schritt 1:** `antworten_lesen()` schreiben: Datei exists → Zeilen nach `schluessel=wert` trennen, unbekannte Schlüssel ignorieren; Datei fehlt → alle Variablen leer. Leeres `ENGINE` bedeutet später „im Terminal nachfragen".
- [ ] **Schritt 2:** Prüfen mit einer Beispiel-Datei in einem Übungsordner: drei Zeilen `engine=strata`, `bild_erzeugung=ja`, `ordner_modus=standard` vorgeben, Skript mit `antworten_lesen; printf '%s|%s|%s\n' "$ENGINE" "$BILD" "$ORDNER_MODUS"` ausführen — erwartet `strata|ja|standard`. Danach dieselbe Übung mit fehlender Datei — erwartet `||`.
- [ ] **Schritt 3:** Version auf 0.1.254.

---

## Task 4 — Qt-Fenster: Nachsehen (Grafikkarte und vorhandene Server)

**Dateien:**
- Ändern: `installer/horst-installer.cpp` (neuer Block im `namespace {}` nach `readPayloadInfo`)
- Ändern: `installer/CMakeLists.txt` (Qt6-Komponente `Network` ergänzen)
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.255)

**Schnittstellen:**
- Erzeugt:
  ```cpp
  struct Nachschau {
      QString kartenName, kartenArch, kartenTreiber;
      int kartenRamMiB = 0;
      bool karteUnbekannt = false;      // ohne compute_cap
      bool hatKarte = false;
      bool llamaDa = false, strataDa = false, ollamaDa = false, lmstudioDa = false;
      QString laufendeAdresse;          // leer, wenn keiner antwortet
      QString laufenderDienst;          // "strata" | "llama" | "ollama" | "lmstudio" | ""
      QString fundText;                 // Zeile für das Fenster
  };
  Nachschau nachsehen();
  ```
- Verbraucht: nichts aus früheren Tasks.

- [ ] **Schritt 1:** Kartenabfrage implementieren: `nvidia-smi --query-gpu=name,compute_cap,driver_version,memory.total --format=csv,noheader,nounits`. Leert die Spalte `compute_cap` → `karteUnbekannt = true`. Ohne `nvidia-smi` → `lspci` nach PCI-Klasse (Zeilenmuster wie in Stratas `install.sh:72`), `hatKarte` nach Vendor-Text.
- [ ] **Schritt 2:** Dateispuren prüfen (Exaktlisten, Entwurf Abschnitt 3 und 6.1): llama.cpp = `/usr/bin/llama-server` oder `~/bin/ki-server.sh`; Strata = `~/.local/share/strata/terminal/current` oder `~/.local/bin/strata`; Ollama = `/usr/bin/ollama` oder `/usr/share/ollama`; LM Studio = `~/.lmstudio/models`. Zusätzlich `pacman -Q` für `llama-cpp`, `ollama`.
- [ ] **Schritt 3:** Port-Sonde mit `QNetworkAccessManager` (kein curl — curl steht in keiner Paketabhängigkeit), Zeitlimit 2 Sekunden: nacheinander `http://127.0.0.1:8080/v1/models`, `http://127.0.0.1:11434/v1/models`, `http://127.0.0.1:1234/v1/models`. Antwort 200 → `laufendeAdresse` und `laufenderDienst` setzen. Antwort 200 auf einem Port, dessen Dienst nicht bekannt ist → `laufenderDienst` bleibt leer (das ist der Fall „läuft, kommt aus keiner bekannten Form").
- [ ] **Schritt 4:** Prüfen: `cmake -S installer -B installer/build -DCMAKE_BUILD_TYPE=Release && cmake --build installer/build --parallel 7` (kein Fehler). Dann das Fenster auf einem Rechner starten, auf dem Strata läuft, und `fundText` in der Titelleiste ausgeben lassen (temporär ein `QLabel`) — erwartet: die Strata-Zeile mit Port 8080.
- [ ] **Schritt 5:** Version auf 0.1.255.

---

## Task 5 — Qt-Fenster: zweite Seite mit Klickboxen

**Dateien:**
- Ändern: `installer/horst-installer.cpp` (`QStackedWidget` um `buildUi()`, neue Seite)
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.256)

**Schnittstellen:**
- Erzeugt:
  ```cpp
  struct Antworten {
      QString engine;        // "strata" | "llama"
      bool bild = false;
      QString ordnerModus;   // "standard" | "eigen"
      QString ordner;        // leer bei "standard"
      QString fluxFassung;   // "voll" | "klein"
  };
  Antworten antwortenSammeln() const;
  QString antwortenSchreiben(const Antworten &) ;   // Pfad der geschriebenen Datei, leer bei Fehler
  ```
- Dateipfad: `QStandardPaths::writableLocation(AppDataLocation)` ist **nicht** gemeint — geschrieben wird ausdrücklich `QDir::homePath() + "/.local/share/horsti/einrichtung-antworten.txt"`, Verzeichnis vorher anlegen.
- Verbraucht: `Nachschau` aus Task 4.

- [ ] **Schritt 1:** `QStackedWidget` um die bestehende Body-Zeile: Seite 0 = heutige Ansicht, Seite 1 = Einrichtung. „Installieren" wechselt auf Seite 1, statt direkt zu installieren.
- [ ] **Schritt 2:** Seite 1 aufbauen: Fund-Zeile aus `Nachschau`; zwei `QRadioButton` (`llama.cpp`, `Strata`) in einer `QButtonGroup`; `QCheckBox` „Bild-Erzeugung mit einrichten"; Radio-Paar „Standardordner des Programms" / „eigenen Ordner wählen oder erstellen" mit `QFileDialog::getExistingDirectory` bei „eigen"; `QRadioButton`-Paar für die FLUX-Fassung mit den Größen 24,6 GB und 9,7 GB.
- [ ] **Schritt 3:** „Weiter"-Knopf: `setEnabled(false)`, solange kein Engine-Radio gewählt ist (E13). Wird eine Engine gefunden, ist ihr Radio vorausgewählt.
- [ ] **Schritt 4:** `antwortenSchreiben()` implementieren: Datei im Modus Truncate, eine Zeile je Schlüssel, `Ordner` nur bei `ordner_modus=eigen`. Rückgabe: leere Zeichenkette, wenn das Verzeichnis nicht angelegt oder die Datei nicht geschrieben werden kann.
- [ ] **Schritt 5:** Prüfen: Build wie in Task 4 Schritt 4. Fenster durchklicken, danach die Datei mit `cat` ansehen — erwartet: fünf Zeilen, `engine=` mit der gewählten Engine.
- [ ] **Schritt 6:** Version auf 0.1.256.

---

## Task 6 — Qt-Fenster: Größen, Zeitansage, Balken

**Dateien:**
- Ändern: `installer/horst-installer.cpp`
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.257)

**Schnittstellen:**
- Erzeugt: `QString groessenText(const Nachschau &, const Antworten &)`, `void zeigeFortschritt(const QString &zweig, qint64 bereits, qint64 gesamt)`
- Verbraucht: `Nachschau`, `Antworten`.

- [ ] **Schritt 1:** Strata-Größe aus `https://github.com/Niko1221/Strata/releases/latest/download/install-manifest.txt` holen (`QNetworkAccessManager` wie in Task 4 Schritt 3), Zeile nach Spalte 1 (`linux-x86_64`) auswählen, Spalten: `plattform version datei prüfsumme größe`.
- [ ] **Schritt 2:** llama.cpp-Zweig: Paketgröße aus der Arch-Paket-API `https://archlinux.org/packages/search/json/?q=llama-cpp` (Feld `compressed_size`, `installed_size`) — 7 590 352 B ≈ 7,2 MB / 18 554 751 B ≈ 18 MB.
- [ ] **Schritt 3:** Zeitansage nur als Hinweis formulieren („Download, das dauert — je nach Verbindung"), nie als zugesagte Minute. Restzeit im Balken aus bereits übertragenen Bytes und verstrichener Zeit (`QElapsedTimer`), nicht aus angenommener Geschwindigkeit.
- [ ] **Schritt 4:** Prüfen: Build; Fenster öffnen; die zwei Größenzeilen müssen ohne Netzzugriff auf 0 umschalten und den Text „Größen konnten nicht ermittelt werden" zeigen statt leer zu bleiben.
- [ ] **Schritt 5:** Version auf 0.1.257.

---

## Task 7 — Qt-Fenster: pacman, dann Übergabe an die Routine

**Dateien:**
- Ändern: `installer/horst-installer.cpp` (`startInstall`, `installFinished`)
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.258)

**Schnittstellen:**
- Erzeugt: `void startEinrichtung()` — startet, nach erfolgreichem pacman, `/opt/Horst/resources/horst --einrichtung` als `QProcess` und hängt dessen Ausgabe in `details_` an.
- Verbraucht: `antwortenSchreiben()` (Task 5), bestehende pacman-Zeilen (`installer/horst-installer.cpp:199-209`).

- [ ] **Schritt 1:** `startInstall()` umbauen: erst `antwortenSchreiben()`, dann wie bisher Paket extrahieren und `pkexec pacman -U` ausführen. Scheitert das Schreiben der Antworten-Datei, bricht die Installation mit Meldung ab, bevor pacman läuft.
- [ ] **Schritt 2:** In `installFinished()` nach Erfolg (Zeile 238) nicht `showSuccess()`, sondern `startEinrichtung()` aufrufen. `showSuccess()` wird zum Abschlussbild nach der Routine.
- [ ] **Schritt 3:** Fortschrittsprotokoll: die Routine schreibt Fortschrittssätze nach stdout im Muster `Fortschritt: <zweig> <bereits>/<gesamt>`. `readOutput()` (Zeile 211-230) bekommt neben dem pacman-Muster einen zweiten `QRegularExpression` dafür und füttert damit `zeigeFortschritt`.
- [ ] **Schritt 4:** `closeEvent` (Zeile 159-168) auf beide Prozesse ausweiten: solange pacman **oder** die Routine läuft, wird das Schließen ignoriert.
- [ ] **Schritt 5:** Prüfen: Build; `./build-installer-arch.sh` durchlaufen lassen; die fertige Datei `electron/dist/Horst-Installer-0.1.258` doppelklicken-ähnlich starten und beobachten: Seite 1 → Klickboxen → Passwort → Balken → Terminalfenster mit der Routine.
- [ ] **Schritt 6:** Version auf 0.1.258.

---

## Task 8 — Routine: Nachsehen und Engine-Zweig llama.cpp (Paket)

**Dateien:**
- Ändern: `src/horsti_einrichtung.sh`
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.259)

**Schnittstellen:**
- Erzeugt: `ziel_port()` → `8080`; `llama_einrichten()`; schreibt `~/.config/llama/server/environment.conf` mit der Zeile `LLAMA_ARG_PORT=8080`.
- Verbraucht: `antworten_lesen()` (Task 3), Antworten-Datei.

- [ ] **Schritt 1:** Fall „auf 8080 antwortet schon ein Server": nicht starten, nicht aktualisieren, Adresse weitergeben (E15). Fall „8080 belegt, antwortet nicht auf `/v1/models`": **nachfragen**, nicht ausweichen (E16).
- [ ] **Schritt 2:** `llama_einrichten()`: Backend-Paket nach festgestellter Karte auswählen (`ggml-cuda` / `ggml-vulkan` / `ggml-hip`), Karte unklar → nachfragen (O12). Installation über `pkexec pacman -S --needed --noconfirm llama-cpp <backend>`. Kein `cmake`, kein `git clone`.
- [ ] **Schritt 3:** `LLAMA_ARG_PORT=8080` in `~/.config/llama/server/environment.conf` schreiben (Verzeichnis vorher anlegen). Ohne diese Zeile landet `llama-server` auf 9931.
- [ ] **Schritt 4:** Prüfen: `bash -n src/horsti_einrichtung.sh`; dann die Funktion in einem Übungsordner mit vorgetäuschtem `pkexec` (Stummel im `PATH`, der nur die Befehlszeile ausgibt) ausführen — erwartet die zwei pacman-Zeilen mit dem Karten-Backend und die geschriebene `environment.conf`.
- [ ] **Schritt 5:** Version auf 0.1.259.

---

## Task 9 — Routine: Engine-Zweig Strata (Übergabe)

**Dateien:**
- Ändern: `src/horsti_einrichtung.sh`
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.260)

**Schnittstellen:**
- Erzeugt: `strata_einrichten()`; `server_pruefen(adresse)` → Erfolg nur, wenn `/health` **und** `/v1/models` antworten.
- Verbraucht: `antworten_lesen()`.

- [ ] **Schritt 1:** `curl -fsSL https://github.com/Niko1221/Strata/releases/latest/download/install.sh -o <arbeitsordner>/install.sh && sh <arbeitsordner>/install.sh` ausführen und auf dessen Ende warten. Kein Root, keine eigenen Pfade erfinden: Standard ist `~/.local/share/strata` (E12).
- [ ] **Schritt 2:** Scheitert dessen Signaturprüfung (`install.sh:122-126`), Meldung übernehmen, **einen** Versuch, dann Ruhe (O9). Kein zweiter Anlauf gegen eine abgelehnte Signatur.
- [ ] **Schritt 3:** `strata launch` im selben Terminal laufen lassen (E6: Strata fragt selbst). Danach die ausgedruckte Adresse ablesen und mit `server_pruefen` verifizieren — der Rückgabewert allein reicht nicht.
- [ ] **Schritt 4:** Adresse mit `config::write_server_hint` vergleichen: die Routine ruft `/opt/Horst/resources/horst --server-hint <adresse>` **nicht** auf; sie schreibt die Adresse in die Antworten-Datei als Zeile `server_adresse=…`, und Task 11 übernimmt das Schreiben in die Merkerdatei.
- [ ] **Schritt 5:** Prüfen: `bash -n`; dann der Zweig in der Übungsumgebung mit einem schon installierten Strata — erwartet: kein erneuter Download, „schon da, wird benutzt", und die geprüfte Adresse in der Antworten-Datei.
- [ ] **Schritt 6:** Version auf 0.1.260.

---

## Task 10 — Routine: Modellordner und Modell

**Dateien:**
- Ändern: `src/horsti_einrichtung.sh`
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.261)

**Schnittstellen:**
- Erzeugt: `modellordner_bestimmen()` → `MODELL_ORDNER`; `modelle_im_ordner()` → Liste der `*.gguf` in **diesem** Ordner.
- Verbraucht: `ORDNER_MODUS`, `ORDNER` (Task 3), `ENGINE` (Task 5).

- [ ] **Schritt 1:** Frage „schon ein Modellordner vorhanden?" ist im Fenster entschieden (Task 5). In der Routine heißt das: `ORDNER_MODUS=eigen` → `ORDNER` benutzen; `standard` → Strata: `~/.local/share/strata`, llama.cpp-Paket: `/usr/share/llama/models`. Kein Durchsuchen (E10).
- [ ] **Schritt 2:** `modelle_im_ordner()` nur im bestimmten Ordner. Sind `.gguf`-Dateien da: fragen, ob eine genommen wird.
- [ ] **Schritt 3:** Sind keine da: llama.cpp → die vier Stufen des bestehenden Katalogs (`src/horsti_llm_server_setup.sh:219-232`, Namen, `TIER_NEED_MB`, `TIER_CTX`, `TIER_MMPROJ`); Strata → **kein** Katalog, Strata wählt selbst in `strata launch`.
- [ ] **Schritt 4:** Vision-Frage nur, wenn ein `mmproj` im Spiel ist.
- [ ] **Schritt 5:** Prüfen: `bash -n`; Übungsdurchlauf mit einem Übungsordner, der zwei `.gguf`-Dateien enthält — erwartet: genau diese zwei Namen zur Auswahl, keine Suche außerhalb.
- [ ] **Schritt 6:** Version auf 0.1.261.

---

## Task 11 — Routine: Abschluss, Merker schreiben, Zusammenfassung

**Dateien:**
- Ändern: `src/horsti_einrichtung.sh`
- Ändern: `src/einrichtung.rs`
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.262)

**Schnittstellen:**
- Erzeugt: `zusammenfassung()` und `merker_schreiben(adresse)` in der Routine. `merker_schreiben` legt `~/.local/share/horsti/.server_hint` als reine Textzeile an — **dasselbe Dateiformat**, das `config::read_server_hint()` aus Task 1 erwartet.
- Verbraucht: `server_adresse` aus Task 9.

- [ ] **Schritt 1:** `merker_schreiben()` am Ende der Routine: die Adresse nach `~/.local/share/horsti/.server_hint` — **nie** direkt in `config.json` (Prüfschwerpunkt 4).
- [ ] **Schritt 2:** Zusammenfassung ausgeben, die auch sagt, **was nicht** eingerichtet wurde: übersprungene Zweige, nicht erreichte Prüfungen, „installiert, aber nicht gestartet" (E15).
- [ ] **Schritt 3:** Kein Terminal vorhanden (`run_script_in_terminal` schlägt fehl): das Qt-Fenster zeigt eine eigene Meldung statt still zu verschwinden (Prüfschwerpunkt 2). Dazu gibt `run_in_terminal()` den FehlerText zurück und Task 7 zeigt ihn in `details_`.
- [ ] **Schritt 4:** Prüfen: `cargo check` und `bash -n`; danach ein kompletter Lauf in der Übungsumgebung und danach `cat ~/.local/share/horsti/.server_hint` — erwartet die Adresse; `cat ~/.local/share/horsti/config.json` darf durch den Lauf **nicht** entstanden sein.
- [ ] **Schritt 5:** Version auf 0.1.262.

---

## Task 12 — Bild-Erzeugung (FLUX) und Umschalter

**Dateien:**
- Ändern: `src/horsti_einrichtung.sh`
- Ändern: `src/flux_umschalter.sh` (Vorlagen-Ausgabe), `src/main.rs:64` (`ensure_umschalter`)
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.263)

**Schnittstellen:**
- Erzeugt: `bild_einrichten()` (nur bei `BILD=ja`); `umschalter_schreiben(engine, server_pfad, modelle_pfad)`.
- Verbraucht: `BILD`, `FLUX_FASSUNG` (Task 3), `MODELL_ORDNER` (Task 10).

- [ ] **Schritt 1:** `stable-diffusion.cpp` besorgen — es gibt **kein** Arch-Paket dafür; gebaut wird mit `cmake` und den Bau-Paketen `cmake`, `glslang`, `spirv-tools`, `vulkan-headers`, `opencl-clhpp`, `openblas`, `lapack` über ein zweites `pkexec`. Bau mit maximal 7 Parallelitäten.
- [ ] **Schritt 2:** FLUX-Modelle in den Modellordner laden, Fassung nach `FLUX_FASSUNG` (voll 24,6 GB / klein 9,7 GB). **Ausgabe** der fertigen Bilder immer `~/Bilder/KI/flux`.
- [ ] **Schritt 3:** `umschalter_schreiben()` setzt die maschinenspezifischen Pfade aus dem gerade Eingereichteten zusammen (heute hart auf einen Strata-Pfad geschrieben, `src/flux_umschalter.sh:26-35`). `ensure_umschalter()` in `src/main.rs:64` greift nur noch, wenn die Datei fehlt.
- [ ] **Schritt 4:** Prüfen: `bash -n`; `cargo check`; danach `ls -l ~/.local/share/horsti/flux_umschalter.sh` — erwartet: Ausführbar-Bit gesetzt (0755) und die Pfade des gerade eingerichteten Zweigs darin.
- [ ] **Schritt 5:** Version auf 0.1.263.

---

## Task 13 — Notfallweg und Gesamtablauf

**Dateien:**
- Ändern: `src/ipc.rs:525` (`run_llm_server_setup` → neue Routine)
- Ändern: `electron/renderer/app.js:110-190` (Willkommensdialog-Texte)
- Ändern: `Cargo.toml`, `electron/package.json` (→ 0.1.264)

**Schnittstellen:**
- Verbraucht: `einrichtung::run_in_terminal()` (Task 2).

- [ ] **Schritt 1:** „Automatisch einrichten" im Willkommensdialog ruft `einrichtung::run_in_terminal()` auf statt `llm_server_setup::run_setup_in_terminal()` (O11). Das alte Skript und sein Modul bleiben unverändert liegen (E19).
- [ ] **Schritt 2:** Dialogtexte prüfen: die Verweise auf Ollama und LM Studio bleiben stehen — sie sind Erkennungsziele, keine Installationsangebote (E14).
- [ ] **Schritt 3:** Gesamtablauf in der Übungsumgebung (`/tmp/horst-installer-uebung/`) von Hand durchspielen: frischer Nutzerordner, Installer starten, Klickboxen setzen, alles einrichten lassen, Horst das erste Mal starten.
- [ ] **Schritt 4:** Erwartet: Willkommensdialog erscheint (Erststart noch da), „kein Server gefunden" erscheint **nicht**, wenn die Routine vorher eine Adresse gemeldet hat; die Zusammenfassung nennt jeden Zweig.
- [ ] **Schritt 5:** Version auf 0.1.264.

---

## Selbstprüfung dieses Plans

- **Entwurf abgedeckt:** E1→Task 4/5, E2→Task 8/9, E3→Task 4/9, E4→Task 12, E5→Task 6, E6→Task 9, E7→Task 5, E9→Task 5, E10→Task 10, E11→globale Constraints, E12→Task 10, E13→Task 5 Schritt 3, E14→Task 4 Schritt 2, E15→Task 8 Schritt 1, E16→Task 8 Schritt 1 und Task 12, E17→globale Constraints, E18→Task 8, E19→Task 2, E20→Task 8/9. O3→globale Constraints (Assistent läuft immer, Task 4 erkennt alles Vorhandene), O4→Task 8 Schritt 3 (Paket-Dienst) und Task 9 Schritt 3, O5→Task 12 Schritt 3, O9→Task 9 Schritt 2, O10→Task 5 Schritt 2, O11→Task 13, O12→Task 8 Schritt 2.
- **Namen durchgehend gleich:** `antworten_lesen`, `antwortenSchreiben`, `Nachschau`/`nachsehen`, `server_hint_path`/`write_server_hint`/`read_server_hint`, `einrichtung::run_in_terminal`, `MODELL_ORDNER`, `server_adresse`.
- **Offene Stelle, bewusst nicht entschieden:** Task 9 Schritt 4 legt fest, dass die Adresse über die Antworten-Datei an Task 11 übergeben wird — nicht über einen zusätzlichen Vorzeichen-Zweig des Backends.
