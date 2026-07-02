# Horst .deb-Installer — Design

## Ziel

Horst (Rust-Backend + Electron-Frontend) soll als installierbares `.deb`-Paket für
Debian/Ubuntu-basierte Systeme (Linux Mint) bereitgestellt werden können, statt nur
über `Horst starten.sh` im Projektbaum lauffähig zu sein.

## Architektur

- `electron-builder` wird als devDependency in `electron/package.json` ergänzt und baut
  das `.deb`-Paket aus der bestehenden Electron-App.
- Das Rust-Backend-Binary (`target/release/horst`) wird über `extraResources` direkt aus
  dem Build-Output referenziert und ins Paket eingebettet — kein manuelles Kopieren
  in den `electron/`-Ordner nötig.
- electron-builder generiert automatisch:
  - die `.desktop`-Datei (Name „Horst", Kategorie „Utility")
  - Installation nach `/opt/Horst/`
  - einen Startbefehl `/usr/bin/horst`
- Kein Autostart beim Login — Start ausschließlich über den Menüeintrag.

## Code-Anpassung: `electron/main.js`

`startBackend()` referenziert aktuell hart:
```js
const backendBin = path.join(__dirname, '..', 'target', 'release', 'horst');
```
Das funktioniert nur im Dev-Baum. Anpassung: Fallunterscheidung über `app.isPackaged`:
- **Dev** (`!app.isPackaged`): bisheriger Pfad `__dirname/../target/release/horst`
- **Gepackt** (`app.isPackaged`): `path.join(process.resourcesPath, 'horst')`
  (dort landet das Binary dank `extraResources`-Konfiguration in electron-builder)

Keine weiteren Verhaltensänderungen an `main.js`.

## Icon

`electron/assets/icon.png` ist aktuell nur 22×22px — zu klein für Desktop-Icon und
`.desktop`-Menüeintrag (electron-builder erwartet mind. 256×256, empfohlen 512×512).

Lösung: vorhandenes Icon wird als Platzhalter auf 512×512 hochskaliert (wird unscharf/
pixelig aussehen, ist aber funktional). Kann später durch ein echtes Icon ersetzt werden,
ohne dass sich am Installer-Setup etwas ändert.

## electron-builder-Konfiguration

In `electron/package.json` unter `"build"`:
- `appId`: `de.huppat.horst`
- `productName`: `Horst`
- `directories.output`: `dist`
- `linux.category`: `Utility`
- `linux.target`: `deb`
- `linux.maintainer`: `huppat@yahoo.de`
- `icon`: `assets/icon.png`
- `extraResources`: `[{ "from": "../target/release/horst", "to": "horst" }]`
- `files`: Standard-Auswahl (main.js, preload.js, renderer/, assets/, package.json;
  node_modules/electron und node_modules/electron-builder werden von electron-builder
  automatisch ausgeschlossen, da devDependencies)

## Build-Skript: `build-installer.sh` (Projekt-Root)

Analog zu `Horst starten.sh`, findet den Projektordner relativ zu sich selbst:

1. `cargo build --release` im Projekt-Root
2. Versions-Check: vergleicht `version` aus `Cargo.toml` und `electron/package.json`,
   bricht mit Fehlermeldung ab, falls sie auseinanderlaufen (verhindert stillen Drift)
3. `cd electron && npx electron-builder --linux deb`
4. Gibt den Pfad zur fertigen `.deb`-Datei aus (landet in `electron/dist/`)

## Verifikation

- `dpkg-deb --info` und `dpkg-deb --contents` auf die gebaute `.deb` prüfen: korrekte
  Metadaten (Name, Version, Maintainer, Description), Binary und `.desktop`-Datei im
  Paket vorhanden.
- Eine tatsächliche Installation via `sudo dpkg -i` verändert das System des Nutzers und
  wird nur nach expliziter Bestätigung durchgeführt, nicht automatisch als Teil des Builds.

## Out of Scope

- Kein AppImage, kein Flatpak/Snap.
- Kein Autostart beim Login.
- Kein echtes Icon-Redesign (nur Hochskalierung des Platzhalters).
- Keine Änderung an `Horst starten.sh` (bleibt für Dev-Workflow bestehen).
- Keine Bündelung eines lokalen LLM-Servers — Horst erwartet weiterhin einen erreichbaren
  API-Endpunkt (Standard `http://127.0.0.1:8080`), das bleibt Nutzer-Verantwortung.
