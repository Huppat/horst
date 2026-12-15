# Übergabe: Horsti soll Programme bedienen (Unreal, Unity, Godot, Blender, CAD)

**Datum:** 28.11.2026
**Herkunft:** Gemessen und gesucht in der Hubix-Sitzung „fix-numlock-hidden-files" (2f4049). Der
Horst-Hauptstrang, an den das angebunden gehört, ist die Sitzung
`878f223b-d5ce-417f-929f-5aabc838fa60` (14 583 Zeilen, 55 MB, letzter Stand 22.11.2026 20:26;
Ablage unter den alten Mount-Ordnern `-run-media-hubi-HiSpeed-home-hubi-temp-horst` und
`-mnt-media-HiSpeed-home-hubi-temp-horst`, nicht unter dem heutigen Projektpfad).
**Rechner der Messung:** Debian 13 trixie, KDE Plasma 6.3, Sitzung `wayland`, KWin 6.3,
Horst-Instanz `/opt/Horst/horsti` lief dabei.

## Worum es geht

Horsti soll Programme wie Unreal Engine, Unity, Godot, Blender und CAD-Programme bedienen und in
Unreal auch Code schreiben. Die Frage war: über welchen Bus bzw. welche Schnittstelle?

## Ergebnis in einem Satz

Es gibt **keinen gemeinsamen Bus** für diese Programme. Der gemeinsame Nenner ist der
**eigene Skriptkanal jedes Programms**: Code hineinschicken, Text zurückbekommen — entweder als
kopfloser Prozess oder als Socket zum laufenden Programm.

## Die drei Türen, die eine Bedienbrücke vorfindet

**1) Die eigene Schnittstelle des Programms** — die einzige, die bei allen vieren existiert.
Siehe Tabelle unten.

**2) Barrierefreiheit (AT-SPI)** — sieht nur nativ erzeugte Fenster von Qt und GTK, nie
selbstgezeichneten Inhalt. An *deiner* Maschine gemessen:

- Der AT-Spi-Bus läuft und ist ein normaler D-Bus: `unix:path=/run/user/1000/at-spi/bus_1`,
  Adresse über `org.a11y.Bus → GetAddress` auf dem Sitzungsbus. Vermittler: `at-spi2-registryd`.
- **25 Programme** eingetragen, darunter `kwin`, `plasmashell`, `kded6`, `dolphin`, `konsole`,
  `firefox-esr`, `kaccess`.
- Lesbar **ohne etwas zu installieren** — die Werkzeuge sind schon da (`busctl`, `gdbus`, `qdbus6`):

  ```bash
  A=$(busctl --user call org.a11y.Bus /org/a11y/bus org.a11y.Bus GetAddress | sed 's/^s //' | tr -d '"')
  DBUS_SESSION_BUS_ADDRESS="$A" qdbus6 --literal org.a11y.atspi.Registry \
      /org/a11y/atspi/accessible/root org.a11y.atspi.Accessible.GetChildren
  ```

  Abwärts über `Accessible.GetChildren`; eine Konsole-Fenster ergibt 192 Objekte bis Tiefe 6,
  ein Dolphin-Fenster 37 bis Tiefe 4 (Rahmen, Werkzeugknöpfe, Reiter, Menüpunkte, je mit Rolle und Name).
- Vorhandene Schnittstellen: `Accessible`, `Action` (**Knöpfe und Menüpunkte auslösen, ohne
  Tastendruck**), `Component`, an Textfeldern zusätzlich `Text` (`CaretOffset`, `CharacterCount`)
  und `EditableText`:

  ```
  EditableText.InsertText(int position, QString text, int length)
  EditableText.SetTextContents(QString newContents)
  EditableText.CutText / DeleteText / CopyText / PasteText
  ```

  In einer Konsole-Fenster saß `EditableText` an **elf** Objekten.
- **Harte Grenze, gemessen:** das Terminal-Objekt selbst (Rolle `terminal`) hat nur `Text`, **kein**
  `EditableText`. In ein Terminalfenster kann man auf diesem Weg nicht schreiben.
- Debian schaltet die Qt-Brücke von sich aus ein: `/etc/environment.d/90qt-a11y.conf` setzt
  `QT_ACCESSIBILITY=1`. Die Bäume hängen also ohne Zutun im Bus.
- **Was fehlt, ist die Focus-Frage** (welches Feld ist dran): Zustände kommen als Bitmaske
  (Suchfeld `16779648`, Terminal `1124075776`), in dieser Konsole gehört kein Bit zu genau einem
  Objekt, und es ist gar kein Ereignisfänger angemeldet (`Registry.GetRegisteredEvents` → leer).
  Vorgesehen ist ein Focus-Ereignishörer (`Registry.RegisterEvent`). Die Nummer des
  „focused"-Bits ließ sich hier nicht belegen: keine Kopfdatei, keine Typlibary
  (`pyatspi` und der `Atspi`-Namespace fehlen) und kein Abruf der Aufzählung.

**3) Tastatureingabe über den Kernel** — die Notlösung, die immer funktioniert und nichts sieht.
Unter Wayland gibt es keine andere Einspeisung: KWin 6.3 bietet `zwp_virtual_keyboard_manager_v1`
und `zwp_input_method_manager_v2` **nicht** an (47 Schnittstellen mit `wayland-info` aufgelistet),
und X11 läuft nur als Xwayland — dessen Fensterbaum enthielt 26 Hilfsfenster und **keine**
KDE-Fenster, `xdotool` und `xclip` sehen native Programme also nicht. Diese Tür braucht
`/dev/uinput` und damit Rechte; im Hubix-Projekt läuft das über eine einzige sudo-Regel
(`/etc/sudoers.d/hubix-diktat`, nur `/usr/bin/hubix-eingabe`).

## Die Programme einzeln

| Programm | eigene Oberfläche? | Skriptkanal | Beleg |
|---|---|---|---|
| **Godot** | ja, komplett selbstgezeichnet → AT-Spi sieht nichts | `--headless`, `-s/--script`, `--check-only`, `--lsp-port`, `--dap-port`, `--debug-server`, `--remote-debug tcp://127.0.0.1:6007` | **geholt** (offizielle Kommandozeilenseite); Standardport 6005 **nicht belegt** |
| **Unity** | ja, IMGUI / UI Toolkit → AT-Spi sieht nichts | `-batchmode -nographics -quit -executeMethod Klasse.Methode` (statische Methode in `Editor/`), `-quitTimeout`, `-createProject`, `-logFile`, `-buildTarget` | **geholt** (Unity-6-Doku). Kein dokumentierter Kanal in den *laufenden* Editor; `EditorInstance.json` und neuere REST-/CLI-Schnittstelle **nicht belegt** |
| **Blender** | ja, eigene OpenGL-Oberfläche (so in der Paketbeschreibung) → AT-Spi sieht nichts | `bpy` als Python-Modul: `pip install bpy`, Version 5.3.0 (10.11.2026) binnt CPython 3.13, 4.2-LTS-Reihe bis 4.5.17, Räder 236–428 MB, GPL-3.0, zusätzlich `--extra-index-url https://download.blender.org/pypi/` | **geholt** (PyPI). `--background --python` **nicht belegt** (Doku-Seite 403) |
| **Unreal Engine** | Rahmen und Menüs = Qt, Editor-Inhalt = Slate → AT-Spi sieht nur den Rahmen | Python in der Engine und „Remote Execution" über Netz (Ports 6766 UDP-Multicast / 6767 TCP **nicht belegt**) | **nicht belegt** — Epic-Doku liefert nur ein Inhaltsverzeichnis, die PyPI-Seite `remote-execution` lud nicht |
| **FreeCAD, KiCad, OpenSCAD** | Qt → AT-Spi-Baum wie Dolphin/Konsole zu erwarten | kopfloser Aufruf bzw. Befehlswerkzeug (`freecadcmd`, `kicad-cli`, `openscad -o`) | **nicht belegt** — KiCad-Doku 404, FreeCAD-Wiki von Cloudflare abgewiesen |

## Gemeinsame Adapterform, die daraus folgt

Ein Adapter pro Programm, alle mit derselben Grundform:

```
{name, fassung, senden(code|handlung), lesen(text), prüfen( erreichbar? )}
```

- `fassung` ist entweder **kopfloser Prozess** (Programm ohne Oberfläche starten, Skript mitgeben,
  stdout lesen — keine Rechte, keine Sitzung, kein Weg an der Oberfläche vorbei) oder
  **Socket** (Port des laufenden Editors anfragen, Code schicken, Antwort lesen).
- AT-Spi nur als **zusätzliche** Tür für Qt-Rahmen: Menüpunkte und Knöpfe über `Action.DoAction`,
  normale Textfelder über `EditableText.InsertText`. Niemals für Godot, Blender, Unity-Inhalt oder
  Slate-Inhalt.
- Tastatureinspeisung nur als letzter Ausweg, und dann mit einer einzigen Rechte-Regel statt
  udev-Regel + Gruppe + Diensteinheit.
- Vorbild im eigenen Haus: Horsti bietet selbst einen Sitzungsbus-Namen `de.horsti.Horsti`
  (gemessen) und einen WebSocket auf `127.0.0.1` mit Port in `HORST_WS_PORT`
  (`docs/howto-connect-horst.md`). Ein Adapter, der *in* Horsti hineinzeigt, wäre derselbe Weg.

## Was als Nächstes zu messen ist

1. **FreeCAD und KiCad** aus der Debian-Quelle installieren (beide da, `godot` nicht — nur `godot3`).
   Dann: erscheint der Qt-Baum im AT-Spi-Bus? Löst `Action.DoAction` einen Menüpunkt aus?
   Funktioniert `freecadcmd skript.py` und `kicad-cli` ohne Oberfläche?
2. **Blender**: Debian-Paket oder `bpy` per pip (binnt CPython 3.13) — prüft die kopflose Tür am
   saubersten.
3. **Godot** als Einzelfile vom Hersteller; dann Sprachdienst- und Fernableben-Port am laufenden
   Editor messen und den Standardport belegen.
4. **Unreal und Unity**: erst die Kanäle aus Quellen belegen, die von hier erreichbar sind
   (Epic-Doku ist Skript-abhängig), dann Messung — Account und mehrere GB nötig.
5. **Focus-Frage** nur klären, wenn Horsti Qt-Dialoge bedienen soll: `Registry.RegisterEvent`
   für `object:state-changed:focused` und prüfen, ob Focus-Ereignisse ankommen; dabei die
   Bitnummern der Zustände aus einer Quelle belegen.

## Nicht geprüft (und absichtlich gelassen)

- Kein wirklicher `InsertText`- oder `DoAction`-Aufruf: das hätte Fenster auf deinem Schreibtisch
  angefasst. Diese Messung brauchst du ausdrücklich als Erlaubnis.
- Firefox meldet 0 Kinder im AT-Spi-Baum — der Baum wird erst bei Bedarf aufgebaut.
- Im Dolphin-Fenster war bis Tiefe 4 kein Textobjekt; das Adressfeld liegt tiefer.
- Die Zustands-Bitnummern (insbesondere `focused`) sind nicht belegt.

## Regel für Horsti aus dieser Sitzung

Auf dem laufenden Schreibtisch des Nutzers gilt: erst Protokoll, Prozesse und Lauf-Dateien lesen,
dann erst etwas ändern; und **nichts, was Fenster, Tastatur oder Maus anfasst, ohne vorher zu
fragen** — der Nutzer testet selbst. Für Rechtschreibung in Texten dieses Projekts: deutsche
Anführungszeichen „…" immer gleich beim ersten Schreiben.
