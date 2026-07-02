# Horst .deb-Installer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Horst als installierbares `.deb`-Paket für Linux Mint/Ubuntu/Debian bereitstellen, gebaut aus dem bestehenden Rust-Backend + Electron-Frontend.

**Architecture:** `electron-builder` (neue devDependency in `electron/package.json`) baut das `.deb` aus der bestehenden Electron-App. Das Rust-Backend-Binary wird per `extraResources` eingebettet. `main.js` wird so angepasst, dass es das Backend-Binary sowohl im Dev-Baum als auch im gepackten Zustand findet. Ein neues `build-installer.sh` im Projekt-Root orchestriert `cargo build --release` → Versions-Check → `electron-builder --linux deb`.

**Tech Stack:** Rust/Cargo, Node.js 18 / npm 9, Electron 31, electron-builder, ImageMagick (`convert`) für die Icon-Skalierung, `dpkg-deb` für Paket-Verifikation.

## Global Constraints

- Kein Autostart beim Login — nur Menüeintrag (Spec: "Kein Autostart beim Login").
- appId: `de.huppat.horst`, productName: `Horst`, maintainer: `huppat@yahoo.de` (Spec: electron-builder-Konfiguration).
- `extraResources`-Mapping: `{ "from": "../target/release/horst", "to": "horst" }` (Spec: electron-builder-Konfiguration).
- `Horst starten.sh` bleibt unverändert (Spec: Out of Scope).
- Kein echtes Icon-Redesign, nur Hochskalierung des vorhandenen 22×22-Platzhalters auf 512×512 (Spec: Icon).
- Keine automatische `sudo dpkg -i`-Installation als Teil des Builds (Spec: Verifikation).

---

### Task 1: Icon auf 512×512 hochskalieren

**Files:**
- Modify: `electron/assets/icon.png` (22×22 → 512×512, überschrieben)

**Interfaces:**
- Produces: `electron/assets/icon.png` als 512×512-PNG, referenziert von Task 3 (`build.icon`) und weiterhin von `main.js` (Fenster-/Tray-Icon, unverändert).

- [ ] **Step 1: Icon-Backup anlegen**

```bash
cp /home/hubi/projekte/horst/electron/assets/icon.png /tmp/claude-1000/-home-hubi-projekte-horst/d78b78f0-3ca1-4f23-af6f-c74acbce6a3f/scratchpad/icon-original-22x22.png
```

- [ ] **Step 2: Icon mit ImageMagick hochskalieren**

```bash
cd /home/hubi/projekte/horst/electron/assets
convert icon.png -filter point -resize 512x512 icon.png
```

`-filter point` (Nearest-Neighbor) vermeidet unnötiges Weichzeichnen eines ohnehin winzigen Platzhalter-Icons.

- [ ] **Step 3: Auflösung verifizieren**

```bash
file /home/hubi/projekte/horst/electron/assets/icon.png
```

Erwartet: Ausgabe enthält `512 x 512`.

- [ ] **Step 4: Commit**

```bash
cd /home/hubi/projekte/horst
git add electron/assets/icon.png
git commit -m "Skaliere Platzhalter-Icon auf 512x512 für Desktop-Integration"
```

---

### Task 2: `main.js` — Backend-Pfad für Dev- und Paket-Modus auflösen

**Files:**
- Modify: `electron/main.js:15-21` (Funktion `startBackend`)

**Interfaces:**
- Consumes: Electron `app.isPackaged` (Standard-API), `process.resourcesPath` (Standard-API).
- Produces: `startBackend()` funktioniert unverändert im Dev-Modus und zusätzlich im gepackten `.deb`-Zustand, wo das Binary unter `process.resourcesPath/horst` liegt (Task 3 richtet dieses Mapping über `extraResources` ein).

- [ ] **Step 1: Aktuellen Code lesen**

`electron/main.js:15-21` sieht aktuell so aus:

```js
function startBackend() {
    const backendBin = path.join(__dirname, '..', 'target', 'release', 'horst');
    backendProcess = spawn(backendBin, [], {
        env: { ...process.env },
        stdio: ['ignore', 'pipe', 'pipe'],
        detached: true, // eigene Prozessgruppe → beim Beenden killbar samt Kindprozessen
    });
```

- [ ] **Step 2: Pfad-Auflösung anpassen**

Ersetze die `backendBin`-Zeile:

```js
function startBackend() {
    const backendBin = app.isPackaged
        ? path.join(process.resourcesPath, 'horst')
        : path.join(__dirname, '..', 'target', 'release', 'horst');
    backendProcess = spawn(backendBin, [], {
        env: { ...process.env },
        stdio: ['ignore', 'pipe', 'pipe'],
        detached: true, // eigene Prozessgruppe → beim Beenden killbar samt Kindprozessen
    });
```

- [ ] **Step 3: Syntax prüfen**

```bash
cd /home/hubi/projekte/horst/electron
node --check main.js
```

Erwartet: keine Ausgabe (Exit-Code 0).

- [ ] **Step 4: Dev-Modus manuell verifizieren**

```bash
cd /home/hubi/projekte/horst
cargo build --release
./electron/node_modules/.bin/electron electron --version
```

(Der zweite Befehl bestätigt nur, dass Electron startfähig ist — der volle App-Start mit Fenster wird in Task 5 end-to-end getestet, sobald das Paket existiert. Hier reicht die Sicherstellung, dass `node --check` sauber durchläuft und das Release-Binary existiert.)

```bash
ls -la /home/hubi/projekte/horst/target/release/horst
```

Erwartet: Datei existiert und ist ausführbar.

- [ ] **Step 5: Commit**

```bash
cd /home/hubi/projekte/horst
git add electron/main.js
git commit -m "Löse Backend-Binary-Pfad für gepackten electron-builder-Build auf"
```

---

### Task 3: electron-builder-Konfiguration in `electron/package.json`

**Files:**
- Modify: `electron/package.json`

**Interfaces:**
- Consumes: `electron/assets/icon.png` (Task 1), `../target/release/horst` (Build-Output von `cargo build --release`, konsumiert von Task 4's `build-installer.sh`).
- Produces: `npm run dist` in `electron/` erzeugt `electron/dist/*.deb`. Dieses npm-Skript wird von `build-installer.sh` (Task 4) aufgerufen.

- [ ] **Step 1: electron-builder als devDependency installieren**

```bash
cd /home/hubi/projekte/horst/electron
npm install --save-dev electron-builder
```

- [ ] **Step 2: `package.json` um `build`-Konfiguration und `author`/`dist`-Skript ergänzen**

Ersetze den Inhalt von `electron/package.json` mit:

```json
{
  "name": "horst",
  "version": "0.1.47",
  "description": "Horst — dein Linux-Assistent",
  "main": "main.js",
  "author": "Huppat <huppat@yahoo.de>",
  "scripts": {
    "start": "electron .",
    "dev": "HORST_DEV=1 electron .",
    "dist": "electron-builder --linux deb"
  },
  "dependencies": {
    "ws": "^8.21.0"
  },
  "devDependencies": {
    "electron": "^31.0.0",
    "electron-builder": "^24.13.3"
  },
  "build": {
    "appId": "de.huppat.horst",
    "productName": "Horst",
    "directories": {
      "output": "dist"
    },
    "icon": "assets/icon.png",
    "extraResources": [
      {
        "from": "../target/release/horst",
        "to": "horst"
      }
    ],
    "linux": {
      "target": "deb",
      "category": "Utility",
      "maintainer": "huppat@yahoo.de"
    }
  }
}
```

(Die genaue `electron-builder`-Version aus Step 1 in `devDependencies` mit dem tatsächlich installierten `^`-Bereich abgleichen, falls `npm install` eine andere Major-Version zieht — `cat node_modules/electron-builder/package.json | grep '"version"'` prüfen und ggf. anpassen.)

- [ ] **Step 3: JSON-Syntax verifizieren**

```bash
cd /home/hubi/projekte/horst/electron
node -e "JSON.parse(require('fs').readFileSync('package.json', 'utf-8')); console.log('OK')"
```

Erwartet: `OK`.

- [ ] **Step 4: Commit**

```bash
cd /home/hubi/projekte/horst
git add electron/package.json electron/package-lock.json
git commit -m "Füge electron-builder-Konfiguration für .deb-Paket hinzu"
```

---

### Task 4: `build-installer.sh` im Projekt-Root

**Files:**
- Create: `build-installer.sh` (Projekt-Root, ausführbar)

**Interfaces:**
- Consumes: `cargo build --release` (Standard-Cargo-Befehl), `npm run dist` aus Task 3, `Cargo.toml`-Version (`[package].version`), `electron/package.json`-Version (`.version`).
- Produces: Ausführbares Skript, das am Ende den Pfad zur fertigen `.deb`-Datei ausgibt. Wird von Task 5 zur end-to-end-Verifikation aufgerufen.

- [ ] **Step 1: Skript schreiben**

```bash
#!/usr/bin/env bash
# Horst .deb-Installer bauen — Rust-Backend + Electron-Frontend in ein Paket.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
cd "$SCRIPT_DIR"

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
npm run dist

DEB_FILE="$(find dist -maxdepth 1 -name '*.deb' | head -n1)"
if [ -z "$DEB_FILE" ]; then
    echo "FEHLER: Keine .deb-Datei in electron/dist gefunden." >&2
    exit 1
fi

echo "==> Fertig: $SCRIPT_DIR/electron/$DEB_FILE"
```

- [ ] **Step 2: Ausführbar machen**

```bash
chmod +x /home/hubi/projekte/horst/build-installer.sh
```

- [ ] **Step 3: Shell-Syntax prüfen**

```bash
bash -n /home/hubi/projekte/horst/build-installer.sh
```

Erwartet: keine Ausgabe (Exit-Code 0).

- [ ] **Step 4: Commit**

```bash
cd /home/hubi/projekte/horst
git add build-installer.sh
git commit -m "Füge build-installer.sh für .deb-Paketerstellung hinzu"
```

---

### Task 5: End-to-End-Build und Paket-Verifikation

**Files:**
- Keine neuen Dateien — nur Ausführung und Verifikation von Task 1–4.

**Interfaces:**
- Consumes: `build-installer.sh` (Task 4), das intern Task 1–3 nutzt.
- Produces: `electron/dist/*.deb` — das finale Installer-Artefakt.

- [ ] **Step 1: Vollständigen Build ausführen**

```bash
cd /home/hubi/projekte/horst
./build-installer.sh
```

Erwartet: Skript durchläuft alle Schritte ohne Fehler und gibt am Ende den Pfad zur `.deb`-Datei aus.

- [ ] **Step 2: Paket-Metadaten prüfen**

```bash
DEB=$(find /home/hubi/projekte/horst/electron/dist -maxdepth 1 -name '*.deb' | head -n1)
dpkg-deb --info "$DEB"
```

Erwartet: `Package: horst` (oder `Package: Horst`, abhängig von electron-builder-Normalisierung), `Maintainer: huppat@yahoo.de`, `Version: 0.1.47`, `Description: Horst — dein Linux-Assistent`.

- [ ] **Step 3: Paket-Inhalt prüfen**

```bash
dpkg-deb --contents "$DEB"
```

Erwartet: Ausgabe enthält
- `./opt/Horst/horst` (Rust-Backend, per `extraResources` eingebettet)
- `./opt/Horst/horst` (Electron-Hauptbinary — Name kann je nach electron-builder-Normalisierung variieren, z.B. `./opt/Horst/Horst`)
- `./usr/share/applications/*.desktop` (Menüeintrag)
- `./usr/share/icons/...` oder eingebettetes Icon im `.desktop`-Verzeichnis

- [ ] **Step 4: `.desktop`-Datei inhaltlich prüfen**

```bash
mkdir -p /tmp/claude-1000/-home-hubi-projekte-horst/d78b78f0-3ca1-4f23-af6f-c74acbce6a3f/scratchpad/deb-check
dpkg-deb -x "$DEB" /tmp/claude-1000/-home-hubi-projekte-horst/d78b78f0-3ca1-4f23-af6f-c74acbce6a3f/scratchpad/deb-check
find /tmp/claude-1000/-home-hubi-projekte-horst/d78b78f0-3ca1-4f23-af6f-c74acbce6a3f/scratchpad/deb-check -name '*.desktop' -exec cat {} \;
```

Erwartet: `.desktop`-Datei enthält `Name=Horst`, `Categories=Utility;` (oder mit weiteren Standard-Kategorien), einen `Exec=`-Eintrag und einen `Icon=`-Eintrag. Kein `X-GNOME-Autostart-enabled` oder Autostart-Verzeichnis (`./etc/xdg/autostart/`) im Paket (bestätigt Global Constraint "kein Autostart").

```bash
dpkg-deb --contents "$DEB" | grep -c 'etc/xdg/autostart' || true
```

Erwartet: `0`.

- [ ] **Step 5: Aufräumen**

```bash
rm -rf /tmp/claude-1000/-home-hubi-projekte-horst/d78b78f0-3ca1-4f23-af6f-c74acbce6a3f/scratchpad/deb-check
```

- [ ] **Step 6: Nutzer über Ergebnis informieren (kein automatischer `dpkg -i`)**

Kein Git-Commit in diesem Task (nur Build-Artefakte, die nicht ins Repo gehören — `electron/dist/` sollte in `.gitignore` stehen, siehe Step 7).

- [ ] **Step 7: `.gitignore` um `electron/dist/` ergänzen**

Prüfe `/home/hubi/projekte/horst/.gitignore` — falls `electron/dist/` fehlt, ergänzen:

```bash
echo "electron/dist/" >> /home/hubi/projekte/horst/.gitignore
```

```bash
cd /home/hubi/projekte/horst
git add .gitignore
git commit -m "Ignoriere electron-builder-Ausgabeverzeichnis"
```
