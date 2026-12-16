const { app, BrowserWindow, Tray, Menu, nativeImage, ipcMain, dialog, screen, shell } = require('electron');
const path = require('path');
const os = require('os');
const fs = require('fs');
const crypto = require('crypto');
const { spawn } = require('child_process');
const WebSocket = require('ws');

// ── Workspace: ein Fenster gehört zu genau einem Projektordner ───────────────
// Der Workspace ist das Zuhause einer Horst-Instanz: sessions/ (Verlauf, Fakten,
// Debug-Dumps) und der Arbeitsordner aller Befehle hängen daran. Er wird HIER
// entschieden und dem Backend mitgegeben, damit Frontend-Profil und Backend-Verlauf
// denselben Wert benutzen — laufen die beiden auseinander, mischen sich Projekte.
function istOrdner(p) {
    try {
        return fs.statSync(p).isDirectory();
    } catch (_) {
        return false;
    }
}

// Der Installationsordner von Horst selbst (packaged: /opt/Horst) — vom Icon
// gestartet ist das der Startordner, und er ist kein Projekt.
function installOrdner() {
    return path.resolve(path.dirname(process.execPath));
}

// Ein Startordner ist nur dann ein Projekt, wenn er nicht irgendwo Systemweites
// oder die Home selbst ist. Sonst würden alle Projekte in dasselbe sessions/ schreiben.
function istSinnvollerStartOrdner(p) {
    const aufgelöst = path.resolve(p);
    if (aufgelöst === path.sep) return false;
    if (aufgelöst === path.resolve(os.homedir())) return false;
    const install = installOrdner();
    if (aufgelöst === install || aufgelöst.startsWith(install + path.sep)) return false;
    return true;
}

// Ordner-Argument aus der Kommandozeile: der Dateimanager übergibt den angewählten
// Ordner (%f). Electron steht je nach Betriebsart selbst an erster oder zweiter
// Stelle, Schalter (»--ozone-platform=…«) werden übersprungen.
function ordnerAusArgumenten() {
    const argumente = process.argv.slice(app.isPackaged ? 1 : 2);
    for (const roh of argumente) {
        if (!roh || roh.startsWith('-')) continue;
        let p = roh.startsWith('file://')
            ? decodeURIComponent(roh.replace(/^file:\/\//, ''))
            : roh;
        p = path.resolve(p);
        if (istOrdner(p)) return p;
        // Eine Datei (über die normale Desktop-Datei) → ihr Ordner zählt
        if (fs.existsSync(p)) {
            const vater = path.dirname(p);
            if (istOrdner(vater)) return vater;
        }
    }
    return null;
}

// Reihenfolge: mitgegebener Ordner → HORST_WORKSPACE → Startordner, wenn er ein
// Projekt ist. Sonst null; dann fragt der Aufruf unten nach.
function workspaceOhneDialog() {
    const argument = ordnerAusArgumenten();
    if (argument) return { ordner: argument, quelle: 'Argument' };
    const umgebung = process.env.HORST_WORKSPACE;
    if (umgebung) return { ordner: path.resolve(umgebung), quelle: 'HORST_WORKSPACE' };
    if (istSinnvollerStartOrdner(process.cwd())) {
        return { ordner: path.resolve(process.cwd()), quelle: 'Startordner' };
    }
    return null;
}

// Eigenes Electron-Profil pro Workspace (spiegelt src/main.rs' HORST_WORKSPACE-Logik) —
// sonst teilen sich mehrere gleichzeitig laufende Horst-Instanzen (verschiedene
// Workspaces) denselben GPU-Cache/Profil-Lock und blockieren sich gegenseitig.
function profilAuf(ordner) {
    const hash = crypto.createHash('sha256').update(ordner).digest('hex').slice(0, 16);
    app.setPath('userData', path.join(app.getPath('userData'), 'workspaces', hash));
}

let workspaceInfo = workspaceOhneDialog();
if (workspaceInfo) profilAuf(workspaceInfo.ordner);

let mainWindow = null;
let tray = null;
let ws = null;
let backendProcess = null;
let wsPort = null;

// ── Backend starten ──────────────────────────────────────────────────────────

function startBackend() {
    const backendBin = app.isPackaged
        ? path.join(process.resourcesPath, 'horst')
        : path.join(__dirname, '..', 'target', 'release', 'horst');
    backendProcess = spawn(backendBin, [], {
        // Der hier entschiedene Workspace, nicht der Startordner des Prozesses —
        // sonst landet der Verlauf von Icon-Starts in einem fremden Ordner.
        env: { ...process.env, HORST_WORKSPACE: workspaceInfo.ordner },
        cwd: workspaceInfo.ordner,
        stdio: ['ignore', 'pipe', 'pipe'],
        detached: true, // eigene Prozessgruppe → beim Beenden killbar samt Kindprozessen
    });

    backendProcess.stdout.on('data', (data) => {
        // Jede Zeile einzeln prüfen — mehrere Zeilen können in einem Chunk ankommen
        for (const line of data.toString().split('\n')) {
            const match = line.trim().match(/^HORST_WS_PORT=(\d+)$/);
            if (match) {
                wsPort = parseInt(match[1], 10);
                connectWebSocket(wsPort);
                break;
            }
        }
    });

    backendProcess.stderr.on('data', (data) => {
        console.error('[Horst Backend]', data.toString());
    });

    backendProcess.on('exit', (code) => {
        console.warn(`Horst Backend beendet (Exit ${code})`);
    });
}

// ── WebSocket Verbindung zum Backend ────────────────────────────────────────

function connectWebSocket(port) {
    ws = new WebSocket(`ws://127.0.0.1:${port}`);

    ws.on('open', () => {
        console.log(`Verbunden mit Horst Backend auf Port ${port}`);
        ws.send(JSON.stringify({ type: 'ping' }));
    });

    ws.on('message', (data) => {
        const msg = JSON.parse(data.toString());
        if (mainWindow && !mainWindow.isDestroyed()) {
            mainWindow.webContents.send('backend-msg', msg);
        }
    });

    ws.on('error', (err) => console.error('WebSocket Fehler:', err));
    ws.on('close', () => {
        console.warn('Verbindung zum Backend verloren');
        ws = null;
    });
}

// ── IPC: Electron ↔ Renderer ────────────────────────────────────────────────

ipcMain.on('send-to-backend', (_event, msg) => {
    if (ws && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify(msg));
    }
});

// Eingabe-History (Pfeiltasten): sie gehört zum Projekt, nicht zum Electron-Profil.
// Vorher lag sie unter ~/.config/horst/workspaces/<hash>/input_history.json und überlebte
// das Löschen von sessions/ kommentarlos — ein „frisch gemachter" Projektordner bekam die
// alten Eingaben trotzdem wieder. Jetzt: <projekt>/sessions/eingabe.json.
function inputHistoryPath() {
    if (!workspaceInfo) return null;
    return path.join(workspaceInfo.ordner, 'sessions', 'eingabe.json');
}

// Der alte Ort, für den einen Umzug beim ersten Start nach dieser Änderung.
function inputHistoryAltPfad() {
    return path.join(app.getPath('userData'), 'input_history.json');
}

ipcMain.handle('load-input-history', () => {
    const neu = inputHistoryPath();
    if (!neu) return [];
    try {
        return JSON.parse(fs.readFileSync(neu, 'utf-8'));
    } catch (_) {
        // Existiert noch die Datei des alten Profils: einmal übernehmen und dort löschen.
        try {
            const alt = inputHistoryAltPfad();
            const inhalts = JSON.parse(fs.readFileSync(alt, 'utf-8'));
            fs.mkdirSync(path.dirname(neu), { recursive: true });
            fs.writeFileSync(neu, JSON.stringify(inhalts));
            fs.rmSync(alt, { force: true });
            return inhalts;
        } catch (__) {
            return [];
        }
    }
});
ipcMain.on('save-input-history', (_event, history) => {
    try {
        // Auf die letzten 200 Einträge begrenzen
        const trimmed = Array.isArray(history) ? history.slice(-200) : [];
        const ziel = inputHistoryPath();
        if (!ziel) return;
        fs.mkdirSync(path.dirname(ziel), { recursive: true });
        fs.writeFileSync(ziel, JSON.stringify(trimmed));
    } catch (_) { /* ignorieren */ }
});

// Wartephase-Sprüche aus assets/thinking.txt laden (leere Liste bei Fehler)
ipcMain.handle('get-thinking-lines', () => {
    try {
        const file = path.join(__dirname, 'assets', 'thinking.txt');
        return fs.readFileSync(file, 'utf-8')
            .split('\n')
            .map((l) => l.trim())
            .filter((l) => l.length > 0);
    } catch (_) {
        return [];
    }
});

// Versionsnummer aus package.json (mit Cargo.toml gekoppelt) für die Titelleiste.
ipcMain.handle('get-version', () => app.getVersion());

// Link im Standard-Browser des Systems öffnen (nur https, nie im App-Fenster).
ipcMain.on('open-external', (_event, url) => {
    if (typeof url === 'string' && url.startsWith('https://')) {
        shell.openExternal(url);
    }
});

// Datei-Dialog (beliebige Datei) — gibt den gewählten Pfad zurück (oder null)
ipcMain.handle('pick-file', async () => {
    const result = await dialog.showOpenDialog(mainWindow, {
        title: 'Datei auswählen',
        properties: ['openFile'],
        filters: [
            { name: 'Alle Dateien', extensions: ['*'] },
            { name: 'Bilder', extensions: ['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'svg'] },
            { name: 'Dokumente', extensions: ['pdf', 'txt', 'md', 'json', 'log', 'csv'] },
        ],
    });
    if (result.canceled || result.filePaths.length === 0) {
        return null;
    }
    return result.filePaths[0];
});

// ── Fenster ──────────────────────────────────────────────────────────────────

function createWindow() {
    // Fenstergröße relativ zum Bildschirm: 33 % Breite, 50 % Höhe
    const { width: screenW, height: screenH } = screen.getPrimaryDisplay().workAreaSize;
    const winWidth = Math.round(screenW * 0.33);
    const winHeight = Math.round(screenH * 0.50);

    mainWindow = new BrowserWindow({
        width: winWidth,
        height: winHeight,
        minWidth: 360,
        minHeight: 400,
        frame: false,
        transparent: false,
        resizable: true,
        webPreferences: {
            preload: path.join(__dirname, 'preload.js'),
            contextIsolation: true,
            nodeIntegration: false,
        },
        icon: path.join(__dirname, 'assets', 'icon.png'),
        // Der Ordner im Titel (Taskleiste, Alt+Tab) zeigt, zu welchem Projekt dieses
        // Fenster gehört — bei zwei offenen Horst-Fenstern die einzige Unterscheidung.
        title: `Horst — ${path.basename(workspaceInfo.ordner)}`,
    });

    mainWindow.loadFile(path.join(__dirname, 'renderer', 'index.html'));

    // Rechtsklick-Menü: Ausschneiden/Kopieren/Einfügen/Alles auswählen. Ohne das gab es
    // keine Möglichkeit, Text aus dem Chat-Fenster per Maus zu kopieren (nur Strg+C).
    mainWindow.webContents.on('context-menu', (_event, params) => {
        Menu.buildFromTemplate([
            { label: 'Ausschneiden', role: 'cut', enabled: params.editFlags.canCut },
            { label: 'Kopieren', role: 'copy', enabled: params.editFlags.canCopy },
            { label: 'Einfügen', role: 'paste', enabled: params.editFlags.canPaste },
            { type: 'separator' },
            { label: 'Alles auswählen', role: 'selectAll', enabled: params.editFlags.canSelectAll },
        ]).popup();
    });

    mainWindow.on('close', (e) => {
        // Beim echten Beenden (quitApp/app.exit) nicht abfangen — Fenster soll zerstört werden.
        if (app.isQuiting) return;
        e.preventDefault();
        mainWindow.hide();
    });
}

// ── Tray ─────────────────────────────────────────────────────────────────────

// Zeigt das Fenster, oder erstellt es neu, falls es (aus welchem Grund auch immer)
// zerstört wurde — sonst bleibt das Tray-Icon nach einer Fensterzerstörung tot.
function showOrCreateWindow() {
    if (mainWindow && !mainWindow.isDestroyed()) {
        mainWindow.show();
    } else {
        createWindow();
    }
}

function createTray() {
    const icon = nativeImage.createFromPath(
        path.join(__dirname, 'assets', 'icon.png')
    );
    tray = new Tray(icon.resize({ width: 22, height: 22 }));
    tray.setToolTip('Horst — dein Linux-Assistent');

    const menu = Menu.buildFromTemplate([
        { label: 'Horst öffnen', click: () => showOrCreateWindow() },
        { type: 'separator' },
        { label: 'Beenden', click: () => quitApp() },
    ]);

    tray.setContextMenu(menu);
    tray.on('click', () => {
        if (mainWindow && !mainWindow.isDestroyed()) {
            mainWindow.isVisible() ? mainWindow.hide() : mainWindow.show();
        } else {
            createWindow();
        }
    });
}

// ── App-Lifecycle ─────────────────────────────────────────────────────────────

app.whenReady().then(async () => {
    // Kein erkennbarer Projektordner (Doppelklick aufs Icon, Start aus / oder $HOME):
    // nachfragen statt still einen fremden Ordner zu nehmen. Das Profil wird hier
    // erst gesetzt — vorher hat nichts userData angefasst, also ist das noch früh genug.
    if (!workspaceInfo) {
        const ergebnis = await dialog.showOpenDialog({
            title: 'Projektordner wählen',
            message: 'Horst gehört zu genau einem Projektordner — Verlauf, Fakten und Befehle liegen dort.',
            buttonLabel: 'Horst hier öffnen',
            defaultPath: os.homedir(),
            properties: ['openDirectory', 'createDirectory'],
        });
        if (ergebnis.canceled || ergebnis.filePaths.length === 0) {
            console.error('Kein Projektordner gewählt — Horst startet nicht.');
            app.exit(1);
            return;
        }
        workspaceInfo = { ordner: path.resolve(ergebnis.filePaths[0]), quelle: 'Dialog' };
        profilAuf(workspaceInfo.ordner);
    }
    // Ein gesetztes HORST_WORKSPACE kann auf einen gelöschten Ordner zeigen. Ohne diese
    // Prüfung schlägt spawn() fehl und Electron stirbt ohne Meldung.
    if (!istOrdner(workspaceInfo.ordner)) {
        try {
            fs.mkdirSync(workspaceInfo.ordner, { recursive: true });
        } catch (e) {
            console.error(`Projektordner nicht benutzbar (${workspaceInfo.ordner}): ${e.message}`);
            app.exit(1);
            return;
        }
    }
    console.log(`Workspace (${workspaceInfo.quelle}): ${workspaceInfo.ordner}`);
    startBackend();
    createWindow();
    createTray();
});

app.on('window-all-closed', (e) => e.preventDefault());

// Beendet das Backend (samt Kindprozessen) und schließt Horst sauber.
function stopBackend() {
    if (!backendProcess || backendProcess.killed) return;
    try {
        // Negative PID = ganze Prozessgruppe (horst + Browser + Hintergrund-Befehle)
        process.kill(-backendProcess.pid, 'SIGTERM');
    } catch (_) {
        try { backendProcess.kill('SIGTERM'); } catch (_) {}
    }
    backendProcess = null;
}

function quitApp() {
    app.isQuiting = true;
    stopBackend();
    app.exit(0);
}

// Fallback, falls die App über einen anderen Weg beendet wird
app.on('before-quit', stopBackend);
