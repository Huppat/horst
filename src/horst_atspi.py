#!/usr/bin/env python3
"""AT-SPI-Helfer für Horst: aktives Fenster lesen und Bedienelemente bedienen."""
import sys
import gi
gi.require_version('Atspi', '2.0')
from gi.repository import Atspi

ACTIONABLE_ROLES = {
    'push button', 'toggle button', 'check box', 'radio button', 'menu item',
    'radio menu item', 'check menu item', 'combo box', 'page tab', 'link',
    'list item', 'spin button', 'slider',
}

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

def active_window(name_filter=None):
    """Das aktive Fenster — oder, mit name_filter, das erste Fenster, dessen Name
    (oder App-Name) den Filter enthält (dann unabhängig vom Aktiv-Status)."""
    d = Atspi.get_desktop(0)
    nf = name_filter.lower() if name_filter else None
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
            elif st(win, 'ACTIVE'):
                return app.get_name(), win
    return None, None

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
        return "FEHLER: Kein aktives Fenster mit Accessibility gefunden. Klicke das gewünschte Fenster einmal an, damit es aktiv ist."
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
        return "FEHLER: Kein aktives Fenster gefunden."
    items = enumerate_actionables(win)
    if n < 1 or n > len(items):
        return f"FEHLER: Element {n} gibt es nicht (Fenster hat {len(items)} bedienbare Elemente). Lies das Fenster neu."
    el = items[n - 1]
    try:
        el.do_action(0)
        return f'Geklickt: {el.get_role_name()} "{el.get_name() or ""}"'
    except Exception as e:
        return f"FEHLER beim Klicken: {e}"

def cmd_type(n, text, name_filter=None):
    _, win = active_window(name_filter)
    if win is None:
        return "FEHLER: Kein aktives Fenster gefunden."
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
