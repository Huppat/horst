# Anleitung: FLUX-Bilder erzeugen

## Warum es ein Skript gibt

Das Modell, über das du denkst, und FLUX teilen sich RAM und VRAM nicht. FLUX kann nur
rechnen, wenn der Modellserver vorher gestoppt wird. Das erledigt dieses fertige Skript:

`~/.local/share/horsti/flux-umschalter.sh`

**Dieses Skript wird benutzt.** Nicht neu erfunden. Nicht versuchen, beide gleichzeitig
laufen zu lassen. Nicht den Nutzer bitten, selbst etwas abzubrechen. Der Modellserver wird
danach in jedem Fall wieder gestartet, auch wenn das Bild fehlgeschlagen ist.

## Aufruf

Ein einziger blockierender Aufruf. Bei `run_shell` `erwartete_dauer_sekunden` nach der
bestellten Größe ausrechnen, nicht aus dem Kopf:

`17 + Anzahl × Steps × 1,25 × Megapixel^1,25 + 140`

Die 140 sind Server stoppen, Neustart und Puffer. Die Pixelzahl geht **nicht** einfach linear
ein: vierfache Pixelzahl kostet das Fünffache an Zeit. Standard (1 Bild, 12 Steps,
1024×1024) → 172, mit **240** gut bedient. Drei Bilder in 2048×2048 → **412**. Der Standard
von 60 Sekunden bricht den Lauf mitten im Bild ab, das Maximum sind **1200**. Das Skript
selbst hat keine Frist mehr — es kommt zurück, wenn FLUX fertig gemeldet hat. Die Zahl hier
ist nur dafür da, dass `run_shell` nicht zu früh abspringt.

Zuerst kommt **immer** der Prompt in Anführungszeichen, danach nur, was vom Standard
abweichen soll. Reihenfolge egal. Kein `%` im Prompt und kein `%` im Namen.

Die Optionsnamen sind **dieselben wie bei `sd-cli`** — es gibt keine eigenen Namen dafür.

```bash
~/.local/share/horsti/flux-umschalter.sh "PROMPT"
~/.local/share/horsti/flux-umschalter.sh "PROMPT" -b 3
~/.local/share/horsti/flux-umschalter.sh "PROMPT" -b 3 --steps 20 -W 1536 -H 1024 -o berg-0711-0145
~/.local/share/horsti/flux-umschalter.sh "PROMPT" -i ~/Bilder/KI/vorlage.jpg --strength 0.55
```

| Option | Standard |
|---|---|
| `-b`, `--batch-count N` | 1 Bild |
| `--steps N` | 12 |
| `-W`, `--width` und `-H`, `--height` | 1024 und 1024 |
| `-o`, `--output NAME` | `flux-<uhrzeit>`, ohne Pfad |
| `-i`, `--init-img BILD` | keine Vorlage (dann nur Text-zu-Bild) |
| `--strength N` | 0,75 — nur zusammen mit `-i` wirksam |

**Jede Option braucht einen Wert.** `--strength` oder `-i` ohne Angabe bricht ab, bevor der
Server gestoppt wird — ein Lauf mit abgeschnittenem Befehl kostet sonst nur Zeit.

## Wenn eine Vorlage mitgegeben wird

`-i` nur, wenn der Nutzer auf ein bestehendes Bild zeigt: „mach daraus …", „in dem Stil wie
dieses Foto", oder er nennt einen Dateinamen. **Den Pfad nicht erfinden** — fehlt er, fragen.

- `--strength 0.45` bis `0.6` hält Aufbau und Proportionen der Vorlage.
- `0.7` bis `0.9` gibt die Vorlage weitgehend auf und behält nur die grobe Idee.
- **Das Seitenverhältnis kommt von der Vorlage**, nicht von `-W`/`-H`. Die längere Seite der
  Vorlage bekommt das größere der beiden bestellten Maße, die andere Seite skaliert im
  Verhältnis mit. Es wird **nichts abgeschnitten** — weder links/rechts noch oben/unten.
  `-W`/`-H` bestimmen nur, wie *groß* das Bild wird.
- Das Skript meldet beides von selbst: `Vorlage: <pfad> (Stärke <wert>)` und, wenn es das Maß
  geändert hat, `Maß an die Vorlage (1629x965) angepasst: 2048x2048 -> 2048x1216`.
- **Die Vorlage ansiehst du auch nicht.** Der Pfad wird weitergegeben, mehr nicht.

## Wie viele Bilder

**Nimm genau das, was der Nutzer gesagt hat.** „ein Bild" → ein Bild. „drei Bilder in
verschiedenen Variationen" → `-b 3`.

Der Seed ist zufällig und wird pro Bild hochgezählt. **Ein** Prompt liefert verschiedene
Bilder — den Prompt mehrfach erfinden ist falsch. Mehrere Läufe sind auch falsch: jeder
einzelne Lauf kostet ~65 Sekunden, in denen du nicht denken kannst.

## Gemessene Zeiten

| | |
|---|---|
| Server stoppen | 23 s |
| FLUX, 1 Bild, 12 Steps, 1024x1024 | 32 s |
| FLUX, 3 Bilder, 12 Steps, 1024x1024 | 62 s |
| FLUX, 3 Bilder, 12 Steps, 2048x2048 | 260 s |
| Server wieder da | 40 s |
| **ein Lauf mit 3 Bildern** | **127 s** |

Sag dem Nutzer vor dem Aufruf in einem Satz, dass es ein paar Minuten dauert und du in der
Zeit nicht antworten kannst.

## Ausgabe

Immer `~/Bilder/KI/flux/`. Mehrere Bilder bekommen die Endung `_0`, `_1`, `_2`.

**Nach dem Lauf brauchst du KEINEN weiteren Aufruf.** Das Skript meldet alles selbst in seiner
eigenen Ausgabe: `N/N images saved`, danach die Liste `Bild(er):` mit Dateiname, Bytezahl und
**md5-Checksumme** pro Bild, und darunter `alle N Checksummen verschieden` oder
`WARNUNG: N Bild(er) mit gleicher Checksumme`. Kein `ls`, kein `md5sum`, kein zweiter
`run_shell`.

**Zwei gleiche Checksummen = dasselbe Bild zweimal.** Das ist ein Fehler und gehört sofort
gemeldet.

**Das Bild selbst ansiehst du nicht.** Kein Bild lesen, kein Bild in den Chat stellen — der
Nutzer hat die Bilder längst gesehen, bevor du etwas zeigst. Ein Satz genügt: fertig oder
fehlgeschlagen, wie viele Bilder, und was die Checksummen sagen.

Falls das Skript meldet, dass der Modellserver **nicht** wieder läuft: das ist wichtiger als
das Bild — dem Nutzer sofort sagen, nicht noch einmal FLUX versuchen.
