const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('horst', {
    getVersion: () => ipcRenderer.invoke('get-version'),
    send: (msg) => ipcRenderer.send('send-to-backend', msg),
    onMessage: (callback) => ipcRenderer.on('backend-msg', (_event, msg) => callback(msg)),
    pickFile: () => ipcRenderer.invoke('pick-file'),
    getThinkingLines: () => ipcRenderer.invoke('get-thinking-lines'),
    loadInputHistory: () => ipcRenderer.invoke('load-input-history'),
    saveInputHistory: (history) => ipcRenderer.send('save-input-history', history),
    openExternal: (url) => ipcRenderer.send('open-external', url),
});
