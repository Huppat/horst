#!/usr/bin/env python3
"""AT-SPI-Helfer für Horsti: aktives Fenster lesen und Bedienelemente bedienen."""
import sys
import time
import gi
gi.require_version('Atspi', '2.0')
from gi.repository import Atspi

Atspi.init()

# Wie lange auf ein noch nicht registriertes Fenster gewartet wird (frisch gestartete
# Programme tauchen erst nach kurzer Verzögerung im AT-SPI-Baum auf).
WINDOW_TIMEOUT = 3.0

ACTIONABLE_ROLES = {
    'push button', 'toggle button', 'check box', 'radio button', 'menu item',
    'radio menu item', 'check menu item', 'combo box', 'page tab', 'link',
    'list item', 'spin button', 'slider',
}

# Harte Sperre gegen versehentliches Abmelden/Herunterfahren über einen GUI-Klick.
# safety.rs (Shell) und dbus.rs (D-Bus) haben je eine eigene Sperre für genau dieses
# Risiko ("Lehre aus dem Cinnamon-Logout-Vorfall") — klicke_element lief bisher OHNE
# jede Prüfung, welches Element getroffen wird. Dritter Weg, dieselbe Lehre.
FORBIDDEN_CLICK_KEYWORDS = (
    # Deutsch
    'abmelden', 'ausloggen', 'sitzung beenden', 'sitzung schließen',
    'herunterfahren', 'ausschalten', 'neu starten', 'neustart',
    'energie sparen', 'ruhezustand', 'bereitschaft',
    # Englisch
    'log out', 'logout', 'log off', 'sign out', 'sign off',
    'end session', 'shut down', 'shutdown', 'power off', 'poweroff',
    'restart', 'reboot', 'suspend', 'hibernate',
)

def is_forbidden_click_target(name):
    lowered = (name or '').strip().lower()
    return bool(lowered) and any(kw in lowered for kw in FORBIDDEN_CLICK_KEYWORDS)

def st(node, name):
    try:
        return node.get_state_set().contains(getattr(Atspi.StateType, name))
    except Exception:
        return False

def is_editable(node):
    try:
        return node.get_role_name() in ('text', 'entry', 'password text') and st(node, 'EDITABLE')
    except Exception:
        return False

def is_actionable(node):
    try:
        if is_editable(node):
            return True
        return node.get_role_name() in ACTIONABLE_ROLES and node.get_n_actions() > 0
    except Exception:
        return False

def _scan_window(name_filter=None):
    """Ein einzelner Durchlauf durch den AT-SPI-Baum. Mit name_filter das erste Fenster,
    dessen Name (oder App-Name) den Filter enthält — sonst das aktive Fenster. Wenn kein
    Fenster ACTIVE ist (kommt bei manchen Fenstermanagern vor), wird das einzige sichtbare
    Nicht-Horsti-Fenster als plausibles Ziel genommen."""
    d = Atspi.get_desktop(0)
    nf = name_filter.lower() if name_filter else None
    candidates = []  # (appname, win) sichtbarer Fenster — Fallback, wenn nichts ACTIVE ist
    for i in range(d.get_child_count()):
        app = d.get_child_at_index(i)
        if app is None:
            continue
        for j in range(app.get_child_count()):
            try:
                win = app.get_child_at_index(j)
            except Exception:
                continue
            if win is None:
                continue
            if nf is not None:
                if nf in (win.get_name() or '').lower() or nf in (app.get_name() or '').lower():
                    return app.get_name(), win
            else:
                if st(win, 'ACTIVE'):
                    return app.get_name(), win
                appname = (app.get_name() or '')
                if st(win, 'SHOWING') and 'horst' not in appname.lower():
                    candidates.append((appname, win))
    # Kein ACTIVE-Fenster: wenn genau ein anderes sichtbar ist, das nehmen.
    if nf is None and len(candidates) == 1:
        return candidates[0]
    return None, None


def active_window(name_filter=None, timeout=WINDOW_TIMEOUT):
    """Wie _scan_window, wartet aber bis zu `timeout` Sekunden, falls das Fenster noch
    nicht registriert ist (frisch gestartete Programme brauchen einen Moment)."""
    deadline = time.time() + timeout
    while True:
        appname, win = _scan_window(name_filter)
        if win is not None:
            return appname, win
        if time.time() >= deadline:
            return None, None
        time.sleep(0.3)


def list_windows():
    """Alle sichtbaren Fenster mit Namen — für hilfreiche Fehlermeldungen."""
    out = []
    try:
        d = Atspi.get_desktop(0)
        for i in range(d.get_child_count()):
            app = d.get_child_at_index(i)
            if app is None:
                continue
            for j in range(app.get_child_count()):
                try:
                    win = app.get_child_at_index(j)
                except Exception:
                    continue
                if win is None or not st(win, 'SHOWING'):
                    continue
                nm = (win.get_name() or '').strip()
                if nm:
                    out.append(f'"{nm}" ({app.get_name()})')
    except Exception:
        pass
    return out


def no_window_error():
    """Aussagekräftige Meldung statt bloß 'kein aktives Fenster'."""
    wins = list_windows()
    if wins:
        liste = '; '.join(wins[:15])
        return ("FEHLER: Zielfenster nicht gefunden. Sichtbare Fenster: " + liste +
                ". Passenden Titel als 'fenster' mitgeben. Bei Unklarheit: frage_nutzer "
                "mit diesen Titeln als 'optionen'.")
    return ("FEHLER: AT-SPI sieht kein Fenster. Zielprogramm ggf. einmal neu starten.")

def walk(node, out, depth=0):
    """DFS in stabiler Reihenfolge — identisch bei read und click."""
    if node is None or depth > 25:
        return
    try:
        if not st(node, 'SHOWING'):
            return
    except Exception:
        return
    out.append(node)
    try:
        n = node.get_child_count()
    except Exception:
        n = 0
    for i in range(min(n, 200)):
        try:
            walk(node.get_child_at_index(i), out, depth + 1)
        except Exception:
            pass

def enumerate_actionables(win):
    flat = []
    walk(win, flat)
    return [n for n in flat if is_actionable(n)]

def cmd_read(name_filter=None):
    appname, win = active_window(name_filter)
    if win is None:
        return no_window_error()
    flat = []
    walk(win, flat)
    lines = [f'Aktives Fenster: "{win.get_name()}" ({appname})', 'Bedienelemente:']
    idx = 0
    for n in flat:
        try:
            role = n.get_role_name()
            name = n.get_name() or ''
        except Exception:
            continue
        if is_actionable(n):
            idx += 1
            extra = ''
            if is_editable(n):
                try:
                    cur = n.query_text().get_text(0, -1) if hasattr(n, 'query_text') else ''
                except Exception:
                    cur = ''
                extra = f' [Textfeld, aktuell: "{cur}"]'
            elif st(n, 'CHECKED'):
                extra = ' [angehakt]'
            lines.append(f'{idx}. {role} "{name}"{extra}')
        elif role in ('label', 'static') and name.strip():
            lines.append(f'   Text: "{name}"')
    if idx == 0:
        lines.append('(keine bedienbaren Elemente gefunden)')
    return '\n'.join(lines)

def cmd_click(n, name_filter=None):
    _, win = active_window(name_filter)
    if win is None:
        return no_window_error()
    items = enumerate_actionables(win)
    if n < 1 or n > len(items):
        return f"FEHLER: Element {n} gibt es nicht (Fenster hat {len(items)} bedienbare Elemente). Lies das Fenster neu."
    el = items[n - 1]
    try:
        name = el.get_name() or ''
    except Exception:
        name = ''
    if is_forbidden_click_target(name):
        return (f'GESPERRT: "{name}" sieht nach Abmelden/Herunterfahren/Neustart aus — '
                'blockiert, keine Ausnahme. Frage den Nutzer.')
    try:
        el.do_action(0)
        return f'Geklickt: {el.get_role_name()} "{el.get_name() or ""}"'
    except Exception as e:
        return f"FEHLER beim Klicken: {e}"

def cmd_type(n, text, name_filter=None):
    _, win = active_window(name_filter)
    if win is None:
        return no_window_error()
    items = enumerate_actionables(win)
    if n < 1 or n > len(items):
        return f"FEHLER: Element {n} gibt es nicht. Lies das Fenster neu."
    el = items[n - 1]
    if not is_editable(el):
        return f'FEHLER: Element {n} ({el.get_role_name()}) ist kein Textfeld.'
    try:
        et = el.query_editable_text()
        et.set_text_contents(text)
        return f'Text eingetragen in Feld {n}: "{text}"'
    except Exception as e:
        return f"FEHLER beim Schreiben: {e}"

def main():
    if len(sys.argv) < 2:
        print("FEHLER: kein Unterbefehl"); return
    cmd = sys.argv[1]
    # Optionaler Fensterfilter: --window <name> am Ende
    wf = None
    args = sys.argv[2:]
    if '--window' in args:
        k = args.index('--window')
        wf = args[k + 1] if k + 1 < len(args) else None
        args = args[:k] + args[k + 2:]
    if cmd == 'read':
        print(cmd_read(wf))
    elif cmd == 'click':
        print(cmd_click(int(args[0]), wf))
    elif cmd == 'type':
        print(cmd_type(int(args[0]), args[1], wf))
    else:
        print(f"FEHLER: unbekannter Unterbefehl '{cmd}'")

if __name__ == '__main__':
    main()
