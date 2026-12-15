const messages = document.getElementById('messages');
const input = document.getElementById('user-input');
const sendBtn = document.getElementById('btn-send');
const einspruchBtn = document.getElementById('btn-einspruch');

let msgIdCounter = 0;
let currentHorstBubble = null;
// Gepufferter Text der laufenden Runde — wird NICHT live angezeigt, solange nicht
// klar ist, ob diese Runde zählt. Erst wenn in dieser Runde wirklich ein Werkzeug
// lief (sicher, kein Retry mehr möglich) oder der Task fertig ist (done), wird der
// Text auf einmal sichtbar. Verhindert, dass eine komplett getippte Antwort bei
// einem Retry wieder verschwindet (live beobachtet 2026-07-10).
let pendingRoundText = '';
// Höchster Retry-Meilenstein (3 oder 7), für den in der aktuellen Fehlschlag-Serie
// schon eine Zwischenmeldung gezeigt wurde — verhindert Wiederholungen, solange
// retry_streak auf demselben Stand verharrt, und wird bei jedem Erfolg (retry_streak
// wieder 0 vom Backend) zurückgesetzt. Siehe maybeShowRetryFeedback().
let lastRetryHintShown = 0;
let pendingApproval = null;
let currentTaskId = null;
let planModeActive = false;
// IDs, die dieses Fenster selbst abgeschickt hat. Deren chat_echo braucht die Oberfläche
// nicht noch einmal — die eigene Blase vom Senden steht schon. Fremde IDs dagegen schon:
// die Nachfolge-Aufgabe einer Einsprache, eine automatische Neuzündung, eine Aufgabe eines
// anderen Clients. Ohne Blase wäre so ein Task im Fenster unsichtbar — kein Text, kein
// Stopp-Knopf, nicht aufhaltbar.
const selbstGesendeteIds = new Set();
// Mitten im Task eingesprochene Sätze, deren Übernahme durch den Runner noch aussteht:
// { text, el } in der Reihenfolge des Drückens.
let einspruecheWartend = [];

// Versionsnummer in der Titelleiste anzeigen
window.horst.getVersion().then((v) => {
    document.getElementById('app-version').textContent = v ? `v${v}` : '';
});

// Eingabe-History (Pfeil hoch/runter, wie in der Shell) — dauerhaft gespeichert
let inputHistory = [];
let historyIndex = 0;       // 0..length; length = aktuelle (nicht gesendete) Eingabe
let historyDraft = '';      // gemerkter Entwurf, bevor zurückgeblättert wurde
window.horst.loadInputHistory().then((h) => {
    inputHistory = Array.isArray(h) ? h : [];
    historyIndex = inputHistory.length;
});

// Wartephase-Sprüche
let thinkingLines = [];
window.horst.getThinkingLines().then((lines) => { thinkingLines = lines || []; });

function setInputValue(val) {
    input.value = val;
    input.selectionStart = input.selectionEnd = val.length; // Cursor ans Ende
}

function historyUp() {
    if (inputHistory.length === 0) return false;
    if (historyIndex === inputHistory.length) historyDraft = input.value; // Entwurf sichern
    if (historyIndex > 0) {
        historyIndex--;
        setInputValue(inputHistory[historyIndex]);
    }
    return true; // Pfeil konsumieren (auch wenn schon am ältesten Eintrag)
}

function historyDown() {
    if (historyIndex >= inputHistory.length) return false; // schon beim Entwurf
    historyIndex++;
    setInputValue(historyIndex === inputHistory.length ? historyDraft : inputHistory[historyIndex]);
    return true;
}

function randomThinking() {
    if (!thinkingLines.length) return '';
    return thinkingLines[Math.floor(Math.random() * thinkingLines.length)];
}

function newId() {
    return `msg-${Date.now()}-${msgIdCounter++}`;
}

// ── Nachrichten anzeigen ─────────────────────────────────────────────────────

function addUserBubble(text) {
    const el = document.createElement('div');
    el.className = 'message user';
    el.textContent = text;
    messages.appendChild(el);
    scrollToBottom();
    return el;
}

function addHorstBubble(text = '') {
    const el = document.createElement('div');
    el.className = 'message horst';
    el.textContent = text;
    messages.appendChild(el);
    scrollToBottom();
    return el;
}

// Macht den bisher nur gepufferten Text der laufenden Runde sichtbar — erst
// aufrufen, wenn feststeht, dass diese Runde zählt (Werkzeug lief, kein Retry mehr
// möglich). Kein-Op, wenn nichts gepuffert ist.
function flushPendingRoundText() {
    if (!pendingRoundText) return;
    removeTyping();
    if (!currentHorstBubble) currentHorstBubble = addHorstBubble();
    currentHorstBubble.textContent += pendingRoundText;
    pendingRoundText = '';
    scrollToBottom();
}

// Willkommens-Dialog beim allerersten Start: erklärt, warum ein lokaler KI-Server
// wichtig ist, und verweist auf fertige Programme (Ollama, LM Studio) als einfachsten
// Weg dahin — kein Installer-Skript, nur Web-Links zum Selbst-Installieren.
function showWelcomeDialog(serverFound) {
    const ov = document.createElement('div');
    ov.id = 'question-overlay';
    ov.innerHTML = `
        <div id="question-box" class="welcome-box">
            <div id="question-title">👋 Willkommen bei Horsti!</div>
            <div id="question-text">
                <p>Damit ich für dich arbeiten kann, brauche ich ein KI-Modell.</p>
                <p>Am besten läuft dafür ein <strong>lokaler KI-Server</strong>: kostenlos, ohne
                Limits, und deine Daten bleiben bei dir. Er muss nicht auf diesem Rechner
                laufen — ich kann auch einen KI-Server auf einem <strong>anderen Rechner in
                deinem Netzwerk</strong> nutzen (dessen Adresse trägst du einfach in den
                Einstellungen ein).</p>
                <p>Am einfachsten geht das mit einem fertigen Programm:
                <a href="#" id="welcome-link-ollama"><strong>Ollama</strong></a> oder
                <a href="#" id="welcome-link-lmstudio"><strong>LM Studio</strong></a> — beide
                installieren sich selbst und laden Modelle per Klick. Oder ich richte dir
                selbst einen lokalen Server ein: ich frage ein paar Dinge ab, installiere
                die Engine passend zu deiner Grafikkarte und lege den Ordner für die
                Modelle an — auf Wunsch auch die Bild-Erzeugung. Das läuft komplett
                automatisch in einem Terminalfenster.</p>
                <p><strong>Hast du schon einen lokalen KI-Server</strong> (z.&nbsp;B. Ollama,
                LM&nbsp;Studio oder llama.cpp) — hier oder im Netzwerk?</p>
            </div>
            <div id="question-buttons">
                <button id="welcome-yes">Ja, habe ich</button>
                <button id="welcome-auto" class="primary">Automatisch einrichten</button>
                <button id="welcome-no">Nein — erstmal mit OpenRouter starten</button>
            </div>
        </div>`;
    document.body.appendChild(ov);

    ov.querySelector('#welcome-link-ollama').onclick = (e) => {
        e.preventDefault();
        window.horst.openExternal('https://ollama.com/download');
    };
    ov.querySelector('#welcome-link-lmstudio').onclick = (e) => {
        e.preventDefault();
        window.horst.openExternal('https://lmstudio.ai/download');
    };

    ov.querySelector('#welcome-yes').onclick = () => {
        ov.remove();
        if (serverFound) {
            addHorstBubble('Lokaler KI-Server gefunden (127.0.0.1:8080) — du bist startklar! 🎉');
        } else {
            // Server läuft woanders (Netzwerk) oder auf anderem Port: Adresse eintragen lassen.
            openSettingsPanel('local');
            showSaveStatus('Trag hier die Adresse deines KI-Servers ein und speichere.');
        }
    };
    ov.querySelector('#welcome-auto').onclick = () => {
        ov.remove();
        window.horst.send({ type: 'run_llm_server_setup' });
        addHorstBubble(
            'Ich richte jetzt einen lokalen KI-Server ein — dafür öffnet sich gleich ein ' +
            'Terminalfenster: es erkennt deine Hardware, fragt ein paar Dinge ab (Engine, ' +
            'Modellordner, Bild-Erzeugung) und richtet sie ein. Das kann eine Weile dauern, ' +
            'den Fortschritt siehst du dort live.'
        );
    };
    ov.querySelector('#welcome-no').onclick = () => {
        ov.remove();
        pendingServerSetup = true;
        openSettingsPanel('openrouter');
        showSaveStatus('Hol dir den kostenlosen Key (Knopf oben), trag ihn ein und speichere.');
    };
}

// Merker: Nutzer hat im Willkommens-Dialog "Nein" gewählt; sobald ein OpenRouter-Key
// gespeichert wird, meldet Horsti sich mit dem Hinweis auf Ollama/LM Studio zurück.
let pendingServerSetup = false;

let pendingPanelMode = null;
function openSettingsPanel(mode) {
    overlay.classList.remove('hidden');
    document.getElementById('save-status').textContent = '';
    pendingPanelMode = mode; // applyConfigToPanel respektiert das (get_config ist asynchron)
    window.horst.send({ type: 'get_config' });
    setMode(pendingPanelMode);
}

// Auswahl-Frage als Chat-Bubble: Klick, Zifferntaste oder Pfeil+Enter; Esc bricht ab.
// Nach der Wahl bleibt die Bubble mit markierter Antwort im Verlauf stehen.
//
// Die letzte Zeile ist immer der Ausweg "Nein, etwas anderes": passt keine der vom Modell
// gesetzten Optionen — im echten Gebrauch eher die Regel als die Ausnahme — öffnet er ein
// Freitextfeld in der Bubble, statt den Task in die leere Antwort und damit in die
// "Keine Antwort erhalten"-Meldung laufen zu lassen. Der Text geht mit klarem Vorsatz ans
// Modell: ohne den müsste es raten, welche seiner Optionen gemeint sein könnte.
const OTHER_OPTION_LABEL = 'Nein, etwas anderes';
const OTHER_ANSWER_PREFIX = 'Keine der Optionen passt. Stattdessen:';

function showChoiceBubble(id, question, options) {
    const choices = options.concat([OTHER_OPTION_LABEL]);
    const otherIdx = choices.length - 1;
    const el = document.createElement('div');
    el.className = 'message horst choice-bubble';
    const rows = choices.map((opt, i) =>
        `<div class="question-option${i === otherIdx ? ' choice-other' : ''}" data-idx="${i}">` +
        `<span class="opt-num">${i + 1}</span>` +
        `<span class="opt-label">${escapeHtml(opt)}</span></div>`).join('');
    el.innerHTML = `
        <div class="choice-question">${escapeHtml(question)}</div>
        <div class="choice-options">${rows}</div>
        <div class="choice-hint">Klicken, Zifferntaste oder ↑/↓ + Enter — Esc bricht ab</div>`;
    messages.appendChild(el);
    scrollToBottom();

    const rowEls = Array.from(el.querySelectorAll('.question-option'));
    let sel = 0;
    let otherBox = null; // schon geöffnetes Freitextfeld des Auswegs (null = noch zu)
    const mark = (i) => {
        sel = (i + rowEls.length) % rowEls.length;
        rowEls.forEach((o, k) => o.classList.toggle('selected', k === sel));
        rowEls[sel].scrollIntoView({ block: 'nearest' });
    };
    const finish = (value, idx) => {
        document.removeEventListener('keydown', onKey);
        el.classList.add('answered');
        el.querySelector('.choice-hint').remove();
        if (otherBox) otherBox.remove();
        rowEls.forEach((o, k) => {
            o.classList.remove('selected');
            o.classList.toggle('chosen', k === idx);
            o.onclick = null;
            o.onmousemove = null;
        });
        window.horst.send({ type: 'answer', id, value });
    };
    const openOther = () => {
        if (otherBox) return;
        otherBox = document.createElement('div');
        otherBox.className = 'choice-other-input';
        otherBox.innerHTML = `
            <textarea rows="3" placeholder="Was soll ich stattdessen tun?"></textarea>
            <div class="choice-other-row">
                <span class="choice-other-hint">Enter schickt — Esc bricht den Task ab</span>
                <button class="choice-other-send">Antworten</button>
            </div>`;
        el.appendChild(otherBox);
        const field = otherBox.querySelector('textarea');
        field.focus();
        mark(otherIdx);
        scrollToBottom();
        const send = () => {
            const text = field.value.trim();
            if (!text) { field.focus(); return; }
            // In der Bubble steht danach dein Text statt des Zeilenlabels — der Verlauf zeigt
            // also, was du wirklich geantwortet hast, nicht bloß "etwas anderes".
            rowEls[otherIdx].querySelector('.opt-label').textContent = text;
            finish(`${OTHER_ANSWER_PREFIX} ${text}`, otherIdx);
        };
        // Eigener Handler, der hier stoppt: solange getippt wird, darf keine Ziffer eine
        // Option auswählen und kein ↑/↓ durch die Liste springen.
        field.addEventListener('keydown', (e) => {
            e.stopPropagation();
            if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); }
            else if (e.key === 'Escape') { e.preventDefault(); finish('', -1); }
        });
        otherBox.querySelector('.choice-other-send').onclick = send;
    };
    const pick = (i) => { if (i === otherIdx) openOther(); else finish(choices[i], i); };
    rowEls.forEach((o, i) => {
        o.onclick = () => pick(i);
        o.onmousemove = () => mark(i);
    });
    const onKey = (e) => {
        // Tasten im Haupt-Eingabefeld gehören dem Tippen, nicht der Karte: seit dem
        // Einspruch ist das Feld während eines Tasks offen, und eine Ziffer oder Enter dort
        // dürfte nicht still die Auswahl verschieben oder den Task beantworten.
        if (e.target === input) return;
        // Ist das Freitextfeld einmal offen, ist der Task entweder beantwortet oder
        // abgebrochen — dazwischen per Zifferntaste die Auswahl zu wechseln wäre ein
        // versehentlicher Abschluss mitten im Tippen.
        if (otherBox) {
            if (e.key === 'Escape') { e.preventDefault(); finish('', -1); }
            return;
        }
        if (e.key === 'ArrowDown') { e.preventDefault(); mark(sel + 1); }
        else if (e.key === 'ArrowUp') { e.preventDefault(); mark(sel - 1); }
        else if (e.key === 'Enter') { e.preventDefault(); pick(sel); }
        else if (e.key === 'Escape') { e.preventDefault(); finish('', -1); }
        else if (/^[1-9]$/.test(e.key)) {
            const i = parseInt(e.key, 10) - 1;
            if (i < rowEls.length) { e.preventDefault(); pick(i); }
        }
    };
    document.addEventListener('keydown', onKey);
    mark(0);
}

function showTyping() {
    removeTyping(); // idempotent — nie zwei Indikatoren gleichzeitig
    const el = document.createElement('div');
    el.className = 'message horst';
    el.id = 'typing';
    el.innerHTML = '<div class="thinking-text"></div><div class="typing-indicator"><span></span><span></span><span></span></div>';
    messages.appendChild(el);
    // Ein Spruch, der stehen bleibt — die Punkte daneben bewegen sich ja schon
    el.querySelector('.thinking-text').textContent = randomThinking();
    scrollToBottom();
}

function removeTyping() {
    const el = document.getElementById('typing');
    if (el) el.remove();
}

// ── Retry-Rauschen eindämmen ─────────────────────────────────────────────────
// Ab dem dritten erfolglosen Versuch in Folge will der Nutzer keine einzelnen
// Fehlermeldungen mehr sehen, sondern nur zwei kurze Zwischenmeldungen (Runde 3
// und 7) statt jeder Einzelmeldung — sonst wirkt der Chat bei einer zähen
// Aufgabe überladen. `retry_streak` kommt vom Backend (0 nach jedem Erfolg).

// Kleine, transiente Einblendung (Runde 3) — nutzt den bestehenden
// Denk-Indikator statt einer eigenen Chat-Blase, verschwindet von selbst,
// sobald die nächste Runde ihn mit einem neuen Text überschreibt.
function showRetryHint(text) {
    showTyping();
    const el = document.getElementById('typing');
    if (el) el.querySelector('.thinking-text').textContent = text;
}

// Richtige Chat-Nachricht (Runde 7) — bleibt im Verlauf stehen.
function showRetryMessage(text) {
    removeTyping();
    addHorstBubble(text);
    currentHorstBubble = null;
    showTyping();
}

function maybeShowRetryFeedback(retryStreak) {
    if (retryStreak === 0) {
        lastRetryHintShown = 0;
        return;
    }
    if (retryStreak === 3 && lastRetryHintShown < 3) {
        lastRetryHintShown = 3;
        showRetryHint('Ist etwas schwieriger. Ich probiere das nochmal anders...');
    } else if (retryStreak === 7 && lastRetryHintShown < 7) {
        lastRetryHintShown = 7;
        showRetryMessage('Ohh das ist aber ein dickes Ding!');
    }
}

function showToolRequest(id, command, reason) {
    removeTyping();
    const el = document.createElement('div');
    el.className = 'message tool-request';
    el.innerHTML = `
        <div style="font-weight:600;margin-bottom:6px;">Horst möchte einen Befehl ausführen:</div>
        <div class="tool-reason">${escapeHtml(reason)}</div>
        <div class="tool-command">${escapeHtml(command)}</div>
        <div class="tool-buttons">
            <button class="btn-approve">Erlauben</button>
            <button class="btn-deny">Ablehnen</button>
        </div>`;
    messages.appendChild(el);
    scrollToBottom();

    el.querySelector('.btn-approve').onclick = () => {
        el.remove();
        window.horst.send({ type: 'approve', id, approved: true });
        // Die Antwort danach wird live gestreamt und erzeugt ihre eigene Bubble
    };
    el.querySelector('.btn-deny').onclick = () => {
        el.remove();
        window.horst.send({ type: 'approve', id, approved: false });
        addHorstBubble('Befehl abgelehnt.');
    };

    pendingApproval = id;
}

function showQuestionDialog(id, question, options = []) {
    // Auswahl-Modus: direkt in den Chat integriert — die Frage erscheint als
    // normale Bubble im Nachrichtenfluss unter den Erklärungen und scrollt mit
    // (kein schwebendes Fenster, das den Text verdeckt).
    if (Array.isArray(options) && options.length > 0) {
        showChoiceBubble(id, question, options);
        return;
    }

    const overlay = document.createElement('div');
    overlay.id = 'question-overlay';
    // Freitext-Frage: kleines Fenster unten überm Eingabefeld, ohne Abdunklung.
    overlay.classList.add('bottom-sheet');

    // Freitext-Modus.
    overlay.innerHTML = `
        <div id="question-box">
            <div id="question-title">Horsti fragt:</div>
            <div id="question-text">${escapeHtml(question)}</div>
            <input type="text" id="question-field" placeholder="Deine Antwort…" autocomplete="off" />
            <div id="question-buttons">
                <button id="question-ok">Antworten</button>
                <button id="question-cancel">Abbrechen</button>
            </div>
        </div>`;
    document.body.appendChild(overlay);

    const field = overlay.querySelector('#question-field');
    field.focus();

    const submit = () => {
        const value = field.value.trim();
        if (!value) return;
        overlay.remove();
        window.horst.send({ type: 'answer', id, value });
    };
    const cancel = () => {
        overlay.remove();
        window.horst.send({ type: 'answer', id, value: '' });
    };

    overlay.querySelector('#question-ok').onclick = submit;
    overlay.querySelector('#question-cancel').onclick = cancel;
    field.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') { e.preventDefault(); submit(); }
        if (e.key === 'Escape') { e.preventDefault(); cancel(); }
    });
}

// Eigener Bestätigungs-Dialog statt natives confirm() — das bricht unter Linux/GTK bei
// rahmenlosen Electron-Fenstern (GLib-GObject-Signalfehler). Ruft onConfirm nur bei "Ja".
function showConfirmDialog(title, message, confirmLabel, onConfirm) {
    const overlay = document.createElement('div');
    overlay.id = 'question-overlay';
    overlay.innerHTML = `
        <div id="question-box">
            <div id="question-title">${escapeHtml(title)}</div>
            <div id="question-text">${escapeHtml(message)}</div>
            <div id="question-buttons">
                <button id="confirm-ok" class="danger">${escapeHtml(confirmLabel)}</button>
                <button id="question-cancel">Abbrechen</button>
            </div>
        </div>`;
    document.body.appendChild(overlay);

    overlay.querySelector('#confirm-ok').onclick = () => {
        overlay.remove();
        onConfirm();
    };
    const cancel = () => overlay.remove();
    overlay.querySelector('#question-cancel').onclick = cancel;
    document.addEventListener('keydown', function onEsc(e) {
        if (e.key === 'Escape') {
            document.removeEventListener('keydown', onEsc);
            cancel();
        }
    });
}

function showPasswordDialog(id) {
    const overlay = document.createElement('div');
    overlay.id = 'password-overlay';
    overlay.innerHTML = `
        <div id="password-box">
            <div id="password-title">Administrator-Passwort</div>
            <div id="password-hint">Horst braucht dein Passwort, um diesen Befehl auszuführen.
                Es wird nur für diese Sitzung im Speicher gehalten, nie gespeichert.</div>
            <input type="password" id="password-field" placeholder="Passwort" autocomplete="off" />
            <div id="password-buttons">
                <button id="password-ok">OK</button>
                <button id="password-cancel">Abbrechen</button>
            </div>
        </div>`;
    document.body.appendChild(overlay);

    const field = overlay.querySelector('#password-field');
    field.focus();

    const submit = () => {
        const value = field.value;
        overlay.remove();
        window.horst.send({ type: 'password', id, value });
    };
    const cancel = () => {
        overlay.remove();
        window.horst.send({ type: 'password', id, value: '' });
    };

    overlay.querySelector('#password-ok').onclick = submit;
    overlay.querySelector('#password-cancel').onclick = cancel;
    field.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') { e.preventDefault(); submit(); }
        if (e.key === 'Escape') { e.preventDefault(); cancel(); }
    });
}

function toolIcon(tool) {
    if (tool === 'read_url') return '🌐';
    if (tool === 'list_dir' || tool === 'search_files' || tool === 'search_in_files') return '📁';
    return '📄';
}

function escapeHtml(str) {
    return str.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');
}

function scrollToBottom() {
    messages.scrollTop = messages.scrollHeight;
}

// ── Token-Anzeige (Statuszeile) ──────────────────────────────────────────────
// Links: der AKTUELLE Schritt (eine Modell-Runde) — tickt live pro Stream-Häppchen
// (Näherung: 1 Häppchen ≈ 1 Token) und rastet am Rundenende auf die echten
// Ausgabe-Tokens der Server-Zählung (usage-Nachricht) ein. Beim Start der nächsten
// Runde beginnt er wieder bei 0. Rechts: ALLE Tokens — Eingabe- plus Ausgabe-Tokens
// jeder Anfrage, über die Laufzeit des Fensters, Nebenaufrufe (Verdichtung,
// Fakten-Scan, Abschluss-Prüfung) und verworfene Retry-Runden mitgezählt.
const tokenTaskEl = document.getElementById('token-task');
const tokenTotalEl = document.getElementById('token-total');
let stepTokens = 0;      // aktueller Schritt (live-Näherung, dann echter Wert)
let stepClosed = false;  // Runde beendet → nächstes Häppchen startet neuen Schritt
let totalTokens = 0;     // Summe echter Werte über die Sitzung

function formatTokens(n) {
    return n.toLocaleString('de-DE');
}
function renderTokenBar() {
    tokenTaskEl.textContent = `Schritt: ${formatTokens(stepTokens)} Tokens`;
    tokenTotalEl.textContent = `Gesamt: ${formatTokens(totalTokens)}`;
}
function resetTaskTokens() {
    stepTokens = 0;
    stepClosed = false;
    renderTokenBar();
}
function countStreamToken() {
    if (stepClosed) { stepTokens = 0; stepClosed = false; } // neue Runde beginnt
    stepTokens += 1;
    renderTokenBar();
}

// ── Denk-Leiste (fester Streifen über der Eingabe, NIE im Chatverlauf) ────────
// Pro Modell-Runde genau EIN Denk-Satz: der letzte abgeschlossene Satz des
// Gedankengangs — dieselbe mechanische Schnittregel wie `last_thought_sentence` im
// Runner, damit Denk-Leiste und FactStore denselben Satz zeigen (kein KI-Aufruf dafür).
// Solange die Runde noch läuft, zeigt die Leiste live die letzten Denk-Zeichen.
// Der Rohtext lebt ausschließlich im Speicher dieser Seite: Horst speichert ihn nirgends
// (siehe `ModelResponse::reasoning`), und im Chatverlauf steht er nie.
// Füllt sich nur bei Servern, die Denktext zurückgeben — OpenRouter ist auf
// `exclude: true` gestellt (siehe `apply_reasoning` in src/api/client.rs), bleibt dort leer.
const reasoningBarEl = document.getElementById('reasoning-bar');
const reasoningCurrentEl = document.getElementById('reasoning-current');
const reasoningToggleEl = document.getElementById('reasoning-toggle');
const reasoningRoundsEl = document.getElementById('reasoning-rounds');
let reasoningRounds = [];   // abgeschlossene Denk-Sätze dieses Tasks, ältester zuerst
let reasoningLive = '';     // Rohtext-Häppchen der laufenden Runde
let reasoningExpanded = false;

// Satzende von hinten, ohne Mittelpunkte in Zahlen/Versionsnummern ("0.1.240", "3.5") —
// sonst wäre mitten in der Zahl die Satzgrenze. Spiegelbild des Rust-Schnitts.
function thoughtSentence(text) {
    const MIN_CHARS = 12;
    const MAX_CHARS = 220;
    const trimmed = text.trim();
    if (!trimmed) return '';
    const isNumberSplitter = (i) =>
        trimmed[i] === '.' && /\d/.test(trimmed[i - 1] || '') && /\d/.test(trimmed[i + 1] || '');
    let end = -1;
    for (let i = trimmed.length - 1; i >= 0; i--) {
        if (!'.!?…:'.includes(trimmed[i]) || isNumberSplitter(i)) continue;
        end = i;
        break;
    }
    if (end < 0) end = trimmed.length - 1;
    let begin = 0;
    for (let i = end - 1; i >= 0; i--) {
        if ('.!?\n…:'.includes(trimmed[i]) && !isNumberSplitter(i)) { begin = i + 1; break; }
    }
    const sentence = trimmed.slice(begin, end + 1).trim();
    if (sentence.length < MIN_CHARS) return '';
    return sentence.length > MAX_CHARS ? sentence.slice(0, MAX_CHARS).trimEnd() + '…' : sentence;
}

function renderReasoningBar() {
    const sentence = thoughtSentence(reasoningLive);
    const shown = sentence || reasoningLive.trim().slice(-160);
    if (!shown && !reasoningRounds.length) {
        // Nie eine leere Denk-Leiste zeigen — ohne erhobenen Denktext bleibt sie zu.
        reasoningBarEl.classList.add('hidden');
        reasoningRoundsEl.classList.add('hidden');
        return;
    }
    reasoningBarEl.classList.remove('hidden');
    // Noch kein vollständiger Satz: die letzten Denk-Zeichen, mit "…" als Ankündigung.
    reasoningCurrentEl.textContent = sentence ? shown : `…${shown}`;
    reasoningToggleEl.textContent = reasoningExpanded ? '▾' : '▸';
    reasoningRoundsEl.classList.toggle('hidden', !reasoningExpanded);
    reasoningRoundsEl.innerHTML = reasoningRounds.map((s) => `<div>${escapeHtml(s)}</div>`).join('');
    if (reasoningExpanded) reasoningRoundsEl.scrollTop = reasoningRoundsEl.scrollHeight;
}

// Runde ist abgeschlossen (Werkzeug-Aufruf, Retry, Rückfrage, Task-Ende): aus ihrem
// Rohtext genau EINEN Satz machen und als eigene Zeile in die Liste stellen.
function closeReasoningRound() {
    const sentence = thoughtSentence(reasoningLive);
    if (sentence) reasoningRounds.push(sentence);
    reasoningLive = '';
    renderReasoningBar();
}

function clearReasoningBar() {
    reasoningRounds = [];
    reasoningLive = '';
    reasoningExpanded = false;
    renderReasoningBar();
}

reasoningBarEl.addEventListener('click', () => {
    reasoningExpanded = !reasoningExpanded;
    renderReasoningBar();
});

// ── Backend-Nachrichten empfangen ────────────────────────────────────────────

window.horst.onMessage((msg) => {
    switch (msg.type) {
        case 'token':
            // Nicht live in eine sichtbare Blase schreiben — nur puffern (siehe
            // pendingRoundText oben). Der Denk-Indikator läuft einfach weiter.
            pendingRoundText += msg.text;
            countStreamToken();
            break;

        case 'reasoning_delta':
            // Denktext in die Denk-Leiste — bewusst NIE in pendingRoundText (wäre die
            // Antwort-Blase) und NIE in den Chatverlauf.
            reasoningLive += msg.text;
            renderReasoningBar();
            break;

        case 'usage':
            // Kommt jetzt pro Modell-Anfrage (seit 0.1.130 war es einmal pro Task, die
            // Gesamtsumme zählte dadurch nur die Schlussrunde).
            // Nebenaufrufe (side_call) lassen den Schritt unberührt — der gehört einer
            // Modell-Runde. Die Gesamtsumme nimmt alles: Eingabe + Ausgabe.
            if (!msg.side_call) {
                stepTokens = msg.round_tokens;
                stepClosed = true;
            }
            totalTokens += msg.all_tokens;
            renderTokenBar();
            break;

        case 'round_start':
            // Die vorige Runde wurde verworfen (Retry) — ihr gepufferter Text war nie
            // sichtbar (siehe 'token' oben), also gibt es auch nichts aufzuräumen außer
            // den Puffer zu leeren. Der Denk-Indikator lief die ganze Zeit durch.
            pendingRoundText = '';
            // Die verworfene Runde hat trotzdem gedacht — ihr Satz bleibt in der Liste
            // stehen (der Nutzer sieht, WEGEN welcher Überlegung neu angesetzt wurde).
            closeReasoningRound();
            maybeShowRetryFeedback(msg.retry_streak || 0);
            break;

        case 'server_wait': {
            // Horst stellt seine eigene Modell-Anfrage zurück, weil ein FLUX-Lauf den
            // Text-Server für die Bildrechnung herunterfährt. Der Task läuft weiter, es
            // wird nur eher angefragt — sichtbar wird, WAS der Umschalter gerade tut, in
            // der Denk-Leiste und in derselben Zeile, nicht als neue Blase nach jeder Meldung.
            showTyping();
            const wartend = document.getElementById('typing');
            if (wartend) wartend.querySelector('.thinking-text').textContent = msg.message;
            break;
        }

        case 'tool_request':
            // Diese Runde ruft ein Werkzeug auf — sie wird sicher nicht mehr retried,
            // also darf der gepufferte Text (die Ankündigung vor dem Aufruf) jetzt
            // sichtbar werden.
            flushPendingRoundText();
            closeReasoningRound(); // diese Runde ist beendet — ihr Denk-Satz wird Zeile
            currentHorstBubble = null; // Text davor ist abgeschlossen
            showToolRequest(msg.id, msg.command, msg.reason);
            break;

        case 'question_request':
            // frage_nutzer ist ein echter Werkzeug-Aufruf — diese Runde wird nicht
            // mehr retried, gepufferter Text davor darf sichtbar werden.
            flushPendingRoundText();
            closeReasoningRound();
            removeTyping();
            currentHorstBubble = null;
            showQuestionDialog(msg.id, msg.question, msg.options || []);
            break;

        case 'external_task':
            // Aufgabe kam von außen (D-Bus), nicht aus dem Eingabefeld — eigene Blase,
            // damit klar ist, woher die folgende Antwort kommt.
            removeTyping();
            currentHorstBubble = null;
            const extEl = document.createElement('div');
            extEl.className = 'message user';
            extEl.textContent = `🔌 Externe Aufgabe: ${msg.text}`;
            messages.appendChild(extEl);
            scrollToBottom();
            showTyping();
            break;

        case 'chat_echo': {
            // Ein Task, den dieses Fenster nicht selbst abgeschickt hat: die Nachfolge-Aufgabe
            // einer Einsprache oder eine automatische Neuzündung nach einem Aufgeben. Ohne
            // diese Blase liefe er im Fenster mit, ohne dass etwas davon zu sehen wäre — und
            // ohne Stopp-Knopf wäre er dem Nutzer nicht mehr zu entziehen.
            if (selbstGesendeteIds.has(msg.id)) break;
            removeTyping();
            currentHorstBubble = null;
            pendingRoundText = '';
            addUserBubble(`📣 Aufgabe: ${msg.text}`);
            setSending(true);
            currentTaskId = msg.id;
            resetTaskTokens();
            clearReasoningBar();
            showTyping();
            break;
        }

        case 'injected': {
            // Der Runner hat den Einspruch jetzt als echten Nutzer-Turn in den laufenden
            // Task gesetzt — die wartende Blase vom Knopfdruck war die Annahme, diese hier
            // ist die Übernahme: ab jetzt liest die KI den Satz in ihrer eigenen Geschichte.
            // Dieselbe Blase wird umgeschrieben, nicht eine zweite dazugestellt.
            const stelle = einspruecheWartend.findIndex((e) => e.text === msg.text);
            if (stelle >= 0) {
                const [eintrag] = einspruecheWartend.splice(stelle, 1);
                eintrag.el.classList.remove('einspruch-wartend');
                eintrag.el.classList.add('einspruch-uebernommen');
                eintrag.el.textContent = `⚡ Einspruch im Verlauf: ${msg.text}`;
            } else {
                // Kein eigener Knopfdruck dahinter — eine Einsprache von anderswo (zweiter
                // Client, D-Bus-Task mit eigenem Einspruch).
                const el = addUserBubble(`⚡ Einspruch im Verlauf: ${msg.text}`);
                el.classList.add('einspruch-uebernommen');
            }
            break;
        }

        case 'welcome':
            showWelcomeDialog(!!msg.server_found);
            break;

        case 'gpu_warning':
            // NVIDIA-Karte ohne brauchbaren Treiber: autarkes Setup-Skript anbieten.
            // Läuft komplett ohne KI in einem sichtbaren Terminalfenster (sudo fragt
            // dort nach dem Passwort) — verbraucht kein OpenRouter-Kontingent.
            showConfirmDialog(
                'NVIDIA-Treiber einrichten?',
                msg.message,
                'Jetzt automatisch installieren',
                () => {
                    window.horst.send({ type: 'run_driver_setup' });
                }
            );
            break;

        case 'password_request':
            flushPendingRoundText();
            removeTyping();
            currentHorstBubble = null;
            showPasswordDialog(msg.id);
            break;

        case 'tool_result': {
            // Falls tool_request diese Runde nicht schon geflusht hat (z.B. Werkzeuge
            // ohne Genehmigungspflicht) — hier ist spätestens klar, dass ein Werkzeug
            // lief, gepufferter Text darf sichtbar werden.
            flushPendingRoundText();
            currentHorstBubble = null; // nächste Antwort kommt in eine frische Bubble
            const retryStreak = msg.retry_streak || 0;
            maybeShowRetryFeedback(retryStreak);
            // Ab dem dritten Fehlschlag in Folge: keine Einzel-Fehlermeldung mehr,
            // nur noch die kurzen Zwischenmeldungen oben (Runde 3/7). Erfolge
            // (msg.ok, retryStreak dann 0 vom Backend) bleiben immer sichtbar.
            if (!msg.ok && retryStreak > 2) {
                showTyping();
                break;
            }
            if (msg.output) {
                if (msg.ok && msg.label) {
                    // Große Text-Ausgabe (z.B. gelesene Datei): eingeklappt, nur Kennung sichtbar
                    const details = document.createElement('details');
                    details.className = 'message horst tool-output-collapsed';
                    const summary = document.createElement('summary');
                    summary.textContent = `${toolIcon(msg.tool)} ${msg.label}`;
                    const pre = document.createElement('pre');
                    pre.textContent = msg.output;
                    details.appendChild(summary);
                    details.appendChild(pre);
                    messages.appendChild(details);
                } else {
                    const el = document.createElement('div');
                    el.className = 'message horst';
                    el.style.fontFamily = 'monospace';
                    el.style.fontSize = '14px';
                    el.style.color = msg.ok ? 'var(--success)' : 'var(--danger)';
                    el.textContent = msg.output;
                    messages.appendChild(el);
                }
                scrollToBottom();
            }
            // Horst arbeitet nach dem Zwischenschritt weiter → Denk-Indikator wieder zeigen
            showTyping();
            break;
        }

        case 'progress_note': {
            // Ein Planschritt ist fertig. Kopf und nächster Schritt kommen aus Horsts
            // eigenem Plan (nachrichtliche Zahlen, kein Modelltext) und bleiben sichtbar;
            // der fortgeschriebene Arbeitsstand dahinter ist einklappbar.
            flushPendingRoundText();
            closeReasoningRound();
            currentHorstBubble = null;
            const box = document.createElement('div');
            box.className = 'message horst progress-note';
            const kopf = document.createElement('div');
            kopf.className = 'progress-kopf';
            const bis = msg.done_step_bis || msg.done_step;
            const mehrere = bis > msg.done_step;
            const weitere = Array.isArray(msg.done_texts) ? msg.done_texts.slice(1) : [];
            kopf.textContent = mehrere
                ? `🧭 Schritte ${msg.done_step}–${bis}/${msg.total_steps} erledigt: ${(msg.done_texts && msg.done_texts[0]) || msg.done_text || '(ohne Schritttext)'} (+${weitere.length} weitere)`
                : `🧭 Schritt ${msg.done_step}/${msg.total_steps} erledigt: ${msg.done_text || '(ohne Schritttext)'}`;
            const weiter = document.createElement('div');
            weiter.className = 'progress-next';
            weiter.textContent = msg.next_text
                ? `→ weiter mit: ${msg.next_text}`
                : '→ Plan fertig, alle Schritte erledigt';
            box.appendChild(kopf);
            // Hat ein einziger Aufruf mehrere Schritte abgehakt, stehen die übrigen Texte
            // darunter — sonst steht unten „Plan fertig", während oben nur ein Schritt
            // gezählt wird.
            if (mehrere && weitere.length) {
                const liste = document.createElement('div');
                liste.className = 'progress-weitere';
                liste.textContent = weitere
                    .map((text, i) => `${msg.done_step + i + 1}. ${text}`)
                    .join('\n');
                box.appendChild(liste);
            }
            box.appendChild(weiter);
            if (msg.state) {
                const details = document.createElement('details');
                const zeile = document.createElement('summary');
                zeile.textContent = 'Arbeitsstand zeigen';
                const stand = document.createElement('pre');
                stand.textContent = msg.state;
                details.appendChild(zeile);
                details.appendChild(stand);
                box.appendChild(details);
            }
            messages.appendChild(box);
            scrollToBottom();
            showTyping();
            break;
        }

        case 'done':
            removeTyping();
            // Letzte Runde dieses Tasks abschließen: die Denk-Leiste bleibt danach stehen
            // (anklickbar), geleert wird sie erst mit der nächsten Nachricht.
            closeReasoningRound();
            pendingRoundText = ''; // msg.text ist maßgeblich, Puffer wird nicht mehr gebraucht
            // msg.text ist die maßgebliche Endfassung: überschreibt den gestreamten Text,
            // damit z.B. eine ehrliche "komme nicht weiter"-Meldung den wiederholten Plan
            // ersetzt (nicht nur, wenn die Bubble leer war).
            if (currentHorstBubble) {
                if (msg.text) currentHorstBubble.textContent = msg.text;
            } else {
                // Nie eine leere Sprechblase erzeugen — wenn das Backend ohne Text
                // fertig meldet, ehrlich sagen statt stumm bleiben.
                addHorstBubble(msg.text || '(Keine Antwort erhalten — bitte erneut versuchen.)');
            }
            currentHorstBubble = null;
            setSending(false);
            break;

        case 'error':
            removeTyping();
            closeReasoningRound();
            pendingRoundText = '';
            // Falls es ein Modell-Ladefehler ist, im Einstellungs-Panel anzeigen
            if (msg.id === 'models') {
                showModelsError(msg.message);
            } else {
                const errEl = addHorstBubble(`Fehler: ${msg.message}`);
                errEl.style.color = 'var(--danger)';
                currentHorstBubble = null;
                setSending(false);
            }
            break;

        case 'skills':
            renderSkillsList(msg.skills);
            break;

        case 'pong':
            break;

        // ── Einstellungs-Antworten ──────────────────────────────────────────
        case 'config':
            applyConfigToPanel(msg);
            break;

        case 'config_saved':
            showSaveStatus('Gespeichert!');
            break;

        case 'history_cleared':
            clearReasoningBar();
            showSaveStatus('Verlauf gelöscht!');
            break;

        case 'models':
            populateModelList(msg.models);
            break;
    }
});

// ── Senden ───────────────────────────────────────────────────────────────────

function setSending(active) {
    if (active) {
        sendBtn.textContent = '⏹ Stopp';
        sendBtn.classList.add('stop-mode');
        sendBtn.disabled = false;
        // Das Eingabefeld bleibt im Lauf eines Tasks benutzbar — sonst müsste der Nutzer
        // erst Stopp drücken, um etwas tippen zu können, und damit wäre sein Task weg.
        // Der Einspruch-Knopf taucht genau in dieser Zeit auf.
        einspruchBtn.classList.remove('hidden');
    } else {
        sendBtn.textContent = 'Senden';
        sendBtn.classList.remove('stop-mode');
        sendBtn.disabled = false;
        input.disabled = false;
        einspruchBtn.classList.add('hidden');
        currentTaskId = null;
        // Der Task ist vorbei: was jetzt noch als "wartet" dasteht, hat seinen Rundenrand nie
        // erlebt. Nichts behaupten — der Satz ist entweder als Nachfolge-Aufgabe weitergelaufen
        // (dann kommt seine chat_echo-Blase) oder mit dem Task weg. Beides ist hier nicht zu
        // wissen, also wird ehrlich umbenannt statt "wartet" stehen gelassen.
        for (const e of einspruecheWartend) {
            e.el.classList.remove('einspruch-wartend');
            e.el.classList.add('einspruch-erledigt');
            e.el.textContent = `⚡ Einspruch — nicht mehr in den laufenden Task gekommen: ${e.text}`;
        }
        einspruecheWartend = [];
    }
}

function sendMessage() {
    const text = input.value.trim();
    if (!text) return;
    input.value = '';
    // In die History aufnehmen (keine direkten Wiederholungen, wie in der Shell)
    if (inputHistory[inputHistory.length - 1] !== text) {
        inputHistory.push(text);
        window.horst.saveInputHistory(inputHistory); // dauerhaft speichern
    }
    historyIndex = inputHistory.length;
    historyDraft = '';
    addUserBubble(text);
    setSending(true);
    showTyping();
    currentHorstBubble = null;
    pendingRoundText = '';
    currentTaskId = newId();
    selbstGesendeteIds.add(currentTaskId);
    resetTaskTokens();
    // Neue Aufgabe = neue Denk-Leiste: die Sätze des vorigen Tasks sind Geschichte.
    clearReasoningBar();
    const planMode = planModeActive;
    // Gilt nur für diese eine Nachricht — Button danach sofort zurücksetzen.
    planModeActive = false;
    document.getElementById('btn-plan-mode').classList.remove('active');
    // Skill-Dropdown gilt ebenfalls nur für diese eine Nachricht.
    const skillSelect = document.getElementById('skill-select');
    const skill = skillSelect.value || undefined;
    skillSelect.value = '';
    window.horst.send({ type: 'chat', id: currentTaskId, text, plan_mode: planMode, skill });
}

// Steht Horst gerade auf einer Antwort von uns (Auswahl-Karte, Freitext-Frage oder
// Genehmigungs-Karte im Chat)? Der "Schritt", auf den ein Einspruch wartet, ist in diesem
// Fall genau dieses Warten — der Runner gibt die Wartesituation durch eine Einsprache nicht
// auf. Ohne den Hinweis wäre "wartet bis zum nächsten Schritt" in dem Fall ein Text, der ins
// Leere läuft, während Horst bis zum Timeout wartet.
function horstWartetAufAntwort() {
    return !!document.querySelector('.message.tool-request')
        || !!document.querySelector('.choice-bubble')
        || !!document.getElementById('question-overlay');
}

// Einspruch: ein Satz mitten in den laufenden Task. Er startet keine neue Aufgabe und er
// bricht nichts ab — der Backend-Runner setzt ihn als echten Nutzer-Turn an der nächsten
// Runden-Grenze ein, also nachdem der gerade laufende Schritt fertig ist.
function sendEinspruch() {
    const text = input.value.trim();
    if (!text) return;
    // Läuft gerade kein Task, ist ein Einspruch einfach eine normale Nachricht.
    if (!currentTaskId) { sendMessage(); return; }
    input.value = '';
    const el = addUserBubble(horstWartetAufAntwort()
        ? `⚡ Einspruch — Horst wartet gerade auf deine Antwort, dein Satz wirkt danach: ${text}`
        : `⚡ Einspruch — wartet bis zum nächsten Schritt: ${text}`);
    el.classList.add('einspruch-wartend');
    einspruecheWartend.push({ text, el });
    window.horst.send({ type: 'inject', id: currentTaskId, text });
}

sendBtn.addEventListener('click', () => {
    if (sendBtn.classList.contains('stop-mode')) {
        if (currentTaskId) {
            window.horst.send({ type: 'cancel', id: currentTaskId });
        }
        removeTyping();
        if (currentHorstBubble) {
            currentHorstBubble.textContent = 'Abgebrochen.';
            currentHorstBubble = null;
        }
        setSending(false);
    } else {
        sendMessage();
    }
});

einspruchBtn.addEventListener('click', () => sendEinspruch());

input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey) {
        e.preventDefault();
        // Enter heißt im Lauf eines Tasks dasselbe wie der Einspruch-Knopf: derselbe Task,
        // eine neue Information. Ein zweiter Task neben dem laufenden wäre nicht das,
        // wofür der Nutzer gerade in das Feld greift.
        if (currentTaskId) sendEinspruch(); else sendMessage();
        return;
    }
    // Pfeil hoch: nur blättern, wenn der Cursor in der ersten Zeile steht
    if (e.key === 'ArrowUp') {
        const beforeCursor = input.value.slice(0, input.selectionStart);
        if (!beforeCursor.includes('\n') && historyUp()) {
            e.preventDefault();
        }
        return;
    }
    // Pfeil runter: nur blättern, wenn der Cursor in der letzten Zeile steht
    if (e.key === 'ArrowDown') {
        const afterCursor = input.value.slice(input.selectionStart);
        if (!afterCursor.includes('\n') && historyDown()) {
            e.preventDefault();
        }
    }
});

// ── Fenster-Buttons ──────────────────────────────────────────────────────────

// ── Datei anhängen (Button + Drag & Drop) ──────────────────────────────────────

const IMG_EXT = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'svg'];

// Erzeugt den passenden Marker: Bilder → [Bild: …] (view_image), sonst → [Datei: …] (read_file)
function fileMarker(path) {
    const ext = (path.split('.').pop() || '').toLowerCase();
    return IMG_EXT.includes(ext) ? `[Bild: ${path}]` : `[Datei: ${path}]`;
}

function appendToInput(text) {
    const prefix = input.value.trim() ? input.value.trim() + ' ' : '';
    input.value = prefix + text + ' ';
    input.focus();
}

document.getElementById('btn-attach').addEventListener('click', async () => {
    const path = await window.horst.pickFile();
    if (!path) return;
    appendToInput(fileMarker(path));
});

document.getElementById('btn-plan-mode').addEventListener('click', () => {
    planModeActive = !planModeActive;
    document.getElementById('btn-plan-mode').classList.toggle('active', planModeActive);
});

// Drag & Drop über das ganze Fenster
const dropOverlay = document.getElementById('drop-overlay');
let dragDepth = 0;

window.addEventListener('dragenter', (e) => {
    e.preventDefault();
    dragDepth++;
    dropOverlay.classList.remove('hidden');
});
window.addEventListener('dragover', (e) => { e.preventDefault(); });
window.addEventListener('dragleave', (e) => {
    e.preventDefault();
    dragDepth--;
    if (dragDepth <= 0) dropOverlay.classList.add('hidden');
});
window.addEventListener('drop', (e) => {
    e.preventDefault();
    dragDepth = 0;
    dropOverlay.classList.add('hidden');
    const files = Array.from(e.dataTransfer.files || []);
    const markers = files
        .map((f) => (f.path ? fileMarker(f.path) : ''))
        .filter(Boolean);
    if (markers.length) appendToInput(markers.join(' '));
});

document.getElementById('btn-minimize').addEventListener('click', () => {
    window.horst.send({ type: 'ping' });
});
document.getElementById('btn-close').addEventListener('click', () => {
    window.close();
});

// ── Einstellungs-Panel ───────────────────────────────────────────────────────

const overlay = document.getElementById('settings-overlay');
const modeTabs = document.querySelectorAll('.mode-tab');
const groupLocal = document.getElementById('group-local');
const groupOpenRouter = document.getElementById('group-openrouter');
const apiBaseField = document.getElementById('field-api-base');
const apiKeyField = document.getElementById('field-api-key');
const modelField = document.getElementById('field-model');
const modelSelect = document.getElementById('field-model-select');
const modelsLoading = document.getElementById('models-loading');
const tempField = document.getElementById('field-temperature');
const tempValue = document.getElementById('temp-value');
const topPField = document.getElementById('field-top-p');
const topKField = document.getElementById('field-top-k');
const reasoningField = document.getElementById('field-reasoning');
let currentMode = 'local';
let tempOverride = null; // null = Server entscheidet, Zahl = Override
// Modell-Feld ist eine einzige UI-Komponente, aber lokal und OpenRouter merken sich
// ihren Wert getrennt — sonst leckt beim Moduswechsel z.B. eine OpenRouter-Modell-ID
// in einen lokalen Request und der lokale Server lehnt sie ab.
let localModel = '';
let openrouterModel = '';
let openrouterApiKey = '';

function applyTempToUI() {
    if (tempOverride === null || tempOverride === undefined) {
        tempValue.textContent = 'Server';
        tempField.value = '0.7'; // neutrale Slider-Position
    } else {
        tempField.value = String(tempOverride);
        tempValue.textContent = Number(tempOverride).toFixed(1);
    }
}

tempField.addEventListener('input', () => {
    tempOverride = parseFloat(tempField.value);
    tempValue.textContent = tempOverride.toFixed(1);
});

// Verdichtungsschwelle (% des Kontextfensters)
const compactField = document.getElementById('field-compact');
const compactValue = document.getElementById('compact-value');
compactField.addEventListener('input', () => {
    compactValue.textContent = `${compactField.value} %`;
});
document.getElementById('btn-temp-reset').addEventListener('click', () => {
    tempOverride = null;
    applyTempToUI();
});

// Einstellungen öffnen
document.getElementById('btn-settings').addEventListener('click', () => {
    overlay.classList.remove('hidden');
    document.getElementById('save-status').textContent = '';
    window.horst.send({ type: 'get_config' });
});

// Skills-Untermenü: Liste beim Aufklappen frisch vom Backend holen
// (so erscheinen neu abgelegte .md-Dateien ohne Neustart).
document.getElementById('skills-details').addEventListener('toggle', (e) => {
    if (e.target.open) {
        document.getElementById('skills-list').textContent = 'Lade…';
        window.horst.send({ type: 'get_skills' });
    }
});

// Skill-Liste rendern: pro Anleitung ein aufklappbarer Eintrag mit Inhalt.
function renderSkillsList(skills) {
    const list = document.getElementById('skills-list');
    list.textContent = '';
    if (!skills || skills.length === 0) {
        list.textContent = 'Keine Anleitungen gefunden.';
        return;
    }
    skills.forEach((s) => {
        const details = document.createElement('details');
        const summary = document.createElement('summary');
        summary.textContent = `📖 ${s.name}`;
        const pre = document.createElement('pre');
        pre.textContent = s.content;
        details.appendChild(summary);
        details.appendChild(pre);
        list.appendChild(details);
    });
    populateSkillSelect(skills);
}

// Dropdown neben "Senden": Anleitung für die nächste Aufgabe erzwingen.
// Bewahrt eine evtl. schon getroffene Auswahl, falls die Liste neu geladen wird.
function populateSkillSelect(skills) {
    const select = document.getElementById('skill-select');
    const previous = select.value;
    select.textContent = '';
    const noneOpt = document.createElement('option');
    noneOpt.value = '';
    noneOpt.textContent = 'Kein Skill';
    select.appendChild(noneOpt);
    (skills || []).forEach((s) => {
        const opt = document.createElement('option');
        opt.value = s.name;
        opt.textContent = s.name;
        select.appendChild(opt);
    });
    if (Array.from(select.options).some((o) => o.value === previous)) {
        select.value = previous;
    }
}

// Skill-Liste einmal beim Start laden, damit das Dropdown von Anfang an gefüllt ist.
window.horst.send({ type: 'get_skills' });

// Einstellungen schließen
document.getElementById('btn-settings-close').addEventListener('click', closeSettings);
overlay.addEventListener('click', (e) => {
    if (e.target === overlay) closeSettings();
});

function closeSettings() {
    overlay.classList.add('hidden');
}

// Sichert die aktuellen Feldwerte in die passende Variable, je nach Tab — muss vor
// jedem Wechsel (Tab-Klick, Speichern) aufgerufen werden, sonst leckt ein Wert in den
// falschen Modus.
function captureCurrentFieldValues() {
    if (currentMode === 'local') {
        localModel = modelField.value.trim();
    } else {
        openrouterModel = modelField.value.trim();
        openrouterApiKey = apiKeyField.value.trim();
    }
}

// Modus wechseln
modeTabs.forEach(tab => {
    tab.addEventListener('click', () => {
        captureCurrentFieldValues();
        setMode(tab.dataset.mode);
    });
});

// Setzt nur die Ansicht + das passende Modell-Feld für den Zielmodus. Das Sichern
// des alten Feldwerts passiert vorher (Tab-Klick) bzw. ist beim initialen Laden
// nicht nötig (applyConfigToPanel setzt localModel/openrouterModel direkt).
function setMode(mode) {
    currentMode = mode;
    modeTabs.forEach(t => t.classList.toggle('active', t.dataset.mode === mode));
    if (mode === 'local') {
        groupLocal.classList.remove('hidden');
        groupOpenRouter.classList.add('hidden');
        modelField.value = localModel;
    } else {
        groupLocal.classList.add('hidden');
        groupOpenRouter.classList.remove('hidden');
        modelField.value = openrouterModel;
        apiKeyField.value = openrouterApiKey;
    }
}

// OpenRouter-Key im Browser holen (öffnet extern, nicht im App-Fenster)
document.getElementById('btn-get-key').addEventListener('click', () => {
    window.horst.openExternal('https://openrouter.ai/keys');
});
document.getElementById('link-ollama').addEventListener('click', (e) => {
    e.preventDefault();
    window.horst.openExternal('https://ollama.com/download');
});
document.getElementById('link-lmstudio').addEventListener('click', (e) => {
    e.preventDefault();
    window.horst.openExternal('https://lmstudio.ai/download');
});

// API-Key anzeigen/verbergen
document.getElementById('btn-show-key').addEventListener('click', () => {
    const isPassword = apiKeyField.type === 'password';
    apiKeyField.type = isPassword ? 'text' : 'password';
});

// Modelle von OpenRouter laden
document.getElementById('btn-fetch-models').addEventListener('click', () => {
    const key = apiKeyField.value.trim();
    if (!key) {
        showSaveStatus('Bitte zuerst den API-Key eingeben.');
        return;
    }
    modelsLoading.classList.remove('hidden');
    document.getElementById('btn-fetch-models').disabled = true;
    modelSelect.innerHTML = '<option value="">Lade…</option>';
    window.horst.send({ type: 'fetch_models', api_key: key });
});

// Modell aus Dropdown in Textfeld übernehmen
modelSelect.addEventListener('change', () => {
    if (modelSelect.value) {
        modelField.value = modelSelect.value;
    }
});

// Einstellungen speichern
document.getElementById('btn-save-settings').addEventListener('click', () => {
    // Aktuelle Feldwerte in die richtigen Variablen übernehmen, bevor gesendet wird.
    captureCurrentFieldValues();

    window.horst.send({
        type: 'save_config',
        mode: currentMode,
        local_api_base: apiBaseField.value.trim() || 'http://127.0.0.1:8080',
        local_model: localModel,
        openrouter_api_key: openrouterApiKey,
        openrouter_model: openrouterModel,
        temperature: tempOverride, // null = Server entscheidet
        top_p: parseFloat(topPField.value),
        top_k: parseInt(topKField.value, 10),
        reasoning_effort: reasoningField.value,
        compact_percent: parseInt(compactField.value, 10),
    });

    // Willkommens-Ablauf: Der Nutzer wollte erstmal mit OpenRouter starten und hat
    // jetzt seinen Key gespeichert → auf Ollama/LM Studio als besseren Dauerweg hinweisen.
    if (pendingServerSetup && openrouterApiKey) {
        pendingServerSetup = false;
        showSaveStatus('Gespeichert! Tipp: Für dauerhaft freies Arbeiten ohne Limits lohnt sich ein lokaler Server über Ollama oder LM Studio.');
    }
});

// Gesprächsverlauf löschen (mit Rückfrage — unwiderruflich)
document.getElementById('btn-clear-history').addEventListener('click', () => {
    showConfirmDialog(
        'Verlauf löschen?',
        'Der gespeicherte Gesprächsverlauf wird unwiderruflich gelöscht.',
        'Löschen',
        () => window.horst.send({ type: 'clear_history' })
    );
});

// Geladene Konfiguration ins Panel eintragen
function applyConfigToPanel(cfg) {
    openrouterApiKey = cfg.openrouter_api_key || '';
    localModel = cfg.local_model || '';
    openrouterModel = cfg.openrouter_model || '';
    apiBaseField.value = cfg.local_api_base || 'http://127.0.0.1:8080';
    // pendingPanelMode: Der Willkommens-Dialog hat das Panel gezielt in einem Modus
    // geöffnet — die asynchrone Config-Antwort darf den nicht zurückschalten.
    setMode(pendingPanelMode || cfg.mode || 'local'); // setzt modelField/apiKeyField passend
    pendingPanelMode = null;
    tempOverride = (cfg.temperature === null || cfg.temperature === undefined) ? null : cfg.temperature;
    applyTempToUI();
    topPField.value = (cfg.top_p === null || cfg.top_p === undefined) ? 0.95 : cfg.top_p;
    topKField.value = (cfg.top_k === null || cfg.top_k === undefined) ? 40 : cfg.top_k;
    // select ohne passenden Wert steht sonst leer da — unbekannte Stufe auf Mittel zurück.
    reasoningField.value = ['off', 'low', 'medium', 'high'].includes(cfg.reasoning_effort)
        ? cfg.reasoning_effort : 'medium';
    const percent = cfg.compact_percent || 75;
    compactField.value = String(percent);
    compactValue.textContent = `${percent} %`;
}

// Modellliste füllen — in drei Gruppen (gratis+Tools, günstig+Tools, Rest), mit
// Text-Badges. In <option> ist kein HTML möglich, deshalb Badges als Text-Suffix.
function populateModelList(models) {
    modelsLoading.classList.add('hidden');
    document.getElementById('btn-fetch-models').disabled = false;

    modelSelect.innerHTML = '<option value="">— Modell wählen —</option>';

    const groups = [
        { id: 0, label: '🆓 Gratis · Tool-fähig' },
        { id: 1, label: '💰 Günstig · Tool-fähig' },
        { id: 2, label: 'Übrige (teurer oder ohne Tools)' },
    ];

    groups.forEach(g => {
        const inGroup = models.filter(m => m.group === g.id);
        if (inGroup.length === 0) return;
        const og = document.createElement('optgroup');
        og.label = g.label;
        inGroup.forEach(m => {
            const opt = document.createElement('option');
            opt.value = m.id;
            const price = m.free ? 'GRATIS' : m.price_label;
            const warn = m.tools ? '' : '⚠ ohne Tools · ';
            opt.textContent = `${m.name || m.id} (${m.context}) — ${warn}${price}`;
            opt.title = m.description;
            og.appendChild(opt);
        });
        modelSelect.appendChild(og);
    });
}

// Modell-Ladefehler
function showModelsError(message) {
    modelsLoading.classList.add('hidden');
    document.getElementById('btn-fetch-models').disabled = false;
    modelSelect.innerHTML = '<option value="">Fehler beim Laden</option>';
    showSaveStatus('Fehler: ' + message);
}

// Speicher-Status anzeigen (kurz, dann ausblenden)
function showSaveStatus(text) {
    const el = document.getElementById('save-status');
    el.textContent = text;
    setTimeout(() => { el.textContent = ''; }, 3000);
}

// ── Begrüßung ────────────────────────────────────────────────────────────────

addHorstBubble('Hallo! Ich bin Horst, dein Linux-Assistent. Was kann ich für dich tun?');
