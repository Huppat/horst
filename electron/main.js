const { app, BrowserWindow, Tray, Menu, nativeImage, ipcMain, dialog, screen, shell } = require('electron');
const path = require('path');
const fs = require('fs');
const crypto = require('crypto');
const { spawn } = require('child_process');
const WebSocket = require('ws');

// Eigenes Electron-Profil pro Workspace (spiegelt src/main.rs' HORST_WORKSPACE-Logik) —
// sonst teilen sich mehrere gleichzeitig laufende Horst-Instanzen (verschiedene
// Workspaces) denselben GPU-Cache/Profil-Lock und blockieren sich gegenseitig.
const workspace = process.env.HORST_WORKSPACE || process.cwd();
const workspaceHash = crypto.createHash('sha256').update(workspace).digest('hex').slice(0, 16);
app.setPath('userData', path.join(app.getPath('userData'), 'workspaces', workspaceHash));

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
        env: { ...process.env },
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

// Eingabe-History (Pfeiltasten) dauerhaft laden/speichern in userData
function inputHistoryPath() {
    return path.join(app.getPath('userData'), 'input_history.json');
}
ipcMain.handle('load-input-history', () => {
    try {
        return JSON.parse(fs.readFileSync(inputHistoryPath(), 'utf-8'));
    } catch (_) {
        return [];
    }
});
ipcMain.on('save-input-history', (_event, history) => {
    try {
        // Auf die letzten 200 Einträge begrenzen
        const trimmed = Array.isArray(history) ? history.slice(-200) : [];
        fs.writeFileSync(inputHistoryPath(), JSON.stringify(trimmed));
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
        title: 'Horst',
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

app.whenReady().then(() => {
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
