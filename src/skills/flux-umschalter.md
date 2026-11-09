# Anleitung: FLUX-Bilder erzeugen

## Warum es ein Skript gibt

Das Modell, über das du denkst, und FLUX teilen sich RAM und VRAM nicht. FLUX kann nur
rechnen, wenn der Modellserver vorher gestoppt wird. Das erledigt dieses fertige Skript:

`~/.local/share/horsti/flux-umschalter.sh`

**Dieses Skript wird benutzt.** Nicht neu erfunden. Nicht versuchen, beide gleichzeitig
laufen zu lassen. Nicht den Nutzer bitten, selbst etwas abzubrechen. Der Modellserver wird
danach in jedem Fall wieder gestartet, auch wenn das Bild fehlgeschlagen ist.

## Welche Fassung hier rechnet

`~/.local/share/horsti/flux_eingerichtet.json` sagt es — auf diesem Rechner **FLUX.3 Klein**:
16 Schritte, Maße als Vielfache von 16, die VAE wird von der FLUX.2-Bestückung mitbenutzt.
Das Skript liest das aus seinem eigenen Maschinenblock, `--steps`, `-W` und `-H` müssen nicht
erfunden werden; ein bestelltes Maß wird auf das Vielfache dieser Maschine gerückt und die
Verschiebung gemeldet. Die Formel und die Zeit-Tabelle unten sind mit dieser Fassung gemessen;
FLUX.2 klein rechnet fast doppelt so lang, siehe die Aufschlüsselung weiter unten.

## Aufruf

Ein einziger blockierender Aufruf. Bei `run_shell` `erwartete_dauer_sekunden` nach der
bestellten Größe ausrechnen, nicht aus dem Kopf:

`7 + Anzahl × Steps × 0,8 × Megapixel^1,25 + 85`

Die 85 sind Server stoppen (26 s), Neustart bis zur Meldung des Modells und Puffer — sie
zählen **ein** Mal pro Umschalt-Vorgang, gleich wie viele Prompte darin stecken. Der
Step-Anteil zählt je Prompt, denn der Textencoder läuft pro Prompt neu. Die Pixelzahl geht
**nicht** einfach linear ein: vierfache Pixelzahl kostet das ~4,9-Fache an Zeit. Standard
(1 Bild, 16 Steps, 1024×1024) → 105, mit **120** gut bedient. Drei Bilder in 1024×1024 →
**130** (gemessen 109). Drei Bilder in 2048×2048 → **309** (gemessen 270), mit **340** gut
bedient. Drei Prompte zu je einem Bild in 1024×1024 → 3 × 20 + 85 = **145**. Der Standard
von 60 Sekunden bricht den Lauf mitten im Bild ab. Das Skript selbst hat keine Frist mehr —
es kommt zurück, wenn FLUX fertig gemeldet hat, und der Server wird erst freigegeben, wenn
sd-cli wirklich weg ist und sein Modell wieder meldet.

`run_shell` hebt die Zeit für Umschalter-Befehle von selbst an, nach der Zahl der
`--prompt-file` und der bestellten Bilder je Durchgang. Deine Zahl ist eine Untergrenze,
kein Deckel: ein Sechs-Prompt-Lauf bekommt auch dann genug Zeit, wenn du zu niedrig
gerechnet hast. Zu hoch rechnen ist die kleinere Gefahr — das Skript meldet sich selbst,
wenn es nicht weiterkommt.

Zuerst kommt **immer** der Prompt in Anführungszeichen, danach nur, was vom Standard
abweichen soll. Reihenfolge egal. Kein `%` im Prompt und kein `%` im Namen.

Die Optionsnamen sind **dieselben wie bei `sd-cli`** — es gibt keine eigenen Namen dafür.

```bash
~/.local/share/horsti/flux-umschalter.sh "PROMPT"
~/.local/share/horsti/flux-umschalter.sh "PROMPT" -b 3
~/.local/share/horsti/flux-umschalter.sh "PROMPT" -b 3 --steps 20 -W 1536 -H 1024 -o berg-0711-0145
~/.local/share/horsti/flux-umschalter.sh "PROMPT" -i ~/Bilder/KI/vorlage.jpg --strength 0.55

# mehrere Bild-Ideen in EINEM Umschalt-Vorgang — der Dateiname wird zum Bildnamen:
~/.local/share/horsti/flux-umschalter.sh --prompt-file ~/Bilder/KI/flux/prompts/suedsee-draufsicht.txt \
                                         --prompt-file ~/Bilder/KI/flux/prompts/suedsee-seitlich.txt \
                                         --prompt-file ~/Bilder/KI/flux/prompts/suedsee-unterwasser.txt
```

| Option | Standard |
|---|---|
| `-b`, `--batch-count N` | 1 Bild |
| `--steps N` | die Fassung dieser Maschine — hier 16 |
| `-W`, `--width` und `-H`, `--height` | 1024 und 1024 |
| `-o`, `--output NAME` | `flux-<uhrzeit>`, ohne Pfad |
| `-i`, `--init-img BILD` | keine Vorlage (dann nur Text-zu-Bild) |
| `--strength N` | 0,75 — nur zusammen mit `-i` wirksam |
| `--prompt-file DATEI` | keine freie Angabe: eine Datei pro Bild-Idee, beliebig oft wiederholt |

`--prompt-file` und ein freier Prompt zusammen sind abgelehnt, `--output` zusammen mit
`--prompt-file` ebenfalls — der Name kommt aus dem Dateinamen der Prompt-Datei. Alle
Prompt-Dateien werden gelesen und geprüft, **bevor** der Server gestoppt wird: eine fehlende
oder leere Datei kostet den Server nicht umsonst.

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
Bilder — denselben Prompt mehrfach erfinden ist falsch. Mehrere getrennte Läufe sind auch
falsch: jeder kostet ein Umschalten, in dessen Zeit du nicht denken kannst.

## Verschiedene Bild-Ideen: Prompt-Dateien statt mehrerer Läufe

`-b N` rechnet N Variationen **desselben** Promptes. Will der Nutzer verschiedene Bilder —
dieselbe Szene aus verschiedenen Perspektiven, vier verschiedene Motive, „einmal Draufsicht,
einmal unter Wasser" — dann sind das **verschiedene Prompts**. Die gehören nicht in einen
`-b`-Stapel, und sie gehören auch nicht in sechs getrennte Aufrufe.

So geht es (der Server hält dabei genau EIN Mal an):

1. **Vorher** alle Prompte ausdenken und schreiben, solange du denken kannst: eine Datei pro
   Bild-Idee nach `~/Bilder/KI/flux/prompts/<name>.txt`. Nie in den Modellordner. Der
   Dateiname wird zum Bildnamen — `suedsee-draufsicht.txt` wird `suedsee-draufsicht.png`,
   also ein Name, der sagt, was zu sehen ist.
2. **Einen** Umschalter-Aufruf, mit einem `--prompt-file` pro Datei. Pro Datei rechnet das
   Skript einen eigenen sd-cli-Durchgang, aber umgeschaltet wird einmal.
3. **Erst nach dem Lauf** wieder denken und berichten. Zwischen zwei Durchgängen kannst du
   nicht antworten — der Server ist absichtlich unten.

Sechs Prompte so gerechnet kosten sechsmal Bildrechnung und **ein** Umschalten. Sechs
getrennte Aufrufe kosten sechsmal beides — genau das ist der Unterschied. `-b` ist
kombinierbar: drei Prompte mit `-b 2` rechnen sechs Bilder in einem Vorgang.

Scheitert ein Durchgang, rechnet das Skript die übrigen trotzdem weiter und meldet am Ende,
welche Durchgänge fehlgeschlagen sind. Ein fehlgeschlagener Durchgang ist kein Grund, den
ganzen Vorgang zu wiederholen — nachfragen, was mit dem einen anders gemeint war.

## Gemessene Zeiten

Gemessen am 8. November 2026 mit FLUX.3 Klein auf dieser Maschine (RTX 4070 SUPER, 12 GiB):

| | |
|---|---|
| Server stoppen | 26 s |
| FLUX, 3 Bilder, 16 Steps, 1024x1024 | 42 s |
| FLUX, 3 Bilder, 16 Steps, 2048x2048 | 204 s |
| Server wieder da | so lange, bis er sein Modell meldet (Obergrenze 180 s) |
| **ein Lauf mit 3 Bildern in 1024x1024** | **109 s** |
| **ein Lauf mit 3 Bildern in 2048x2048** | **270 s** |

Aufgeschlüsselt gemessen am 9. November 2026, sechs **getrennte** Läufe mit FLUX.2 klein
(2048×2048, 20 Steps, je ein Bild): 1280 s insgesamt — 720 s Bildrechnung, 217 s für sechsmal
umschalten, 343 s Denken zwischen den Läufen. Ein Umschalt-Vorgang mit sechs Prompt-Dateien
rechnet dieselben 720 s Bildrechnung, aber einmal umschalten und Denken nur vor und nach dem
ganzen Vorgang. FLUX.2 klein ist dabei fast doppelt so langsam wie FLUX.3 klein (6,2-6,3 s je
Step gegenüber 3,7-3,8 s), weil es 7,5 GB Diffusionsmodell über die Karte schiebt statt 4,6 GB.

Sag dem Nutzer vor dem Aufruf in einer Meldung, dass es ein paar Minuten dauert und du in der
Zeit nicht antworten kannst — bei mehreren Prompten sag auch, wie viele Bilder es werden.

## Ausgabe

Immer `~/Bilder/KI/flux/`. Ein Bild heißt `name.png`, mehrere Bilder eines Durchgangs
bekommen die Endung `_0`, `_1`, `_2`. Bei Prompt-Dateien ist `name` der Name der
Prompt-Datei.

**Es wird nichts gelöscht und nichts überschrieben.** Bilder aus früheren Läufen bleiben
stehen, wo sie sind. Ist ein Name schon vergeben, meldet das Skript
`Name 'x' ist in … schon vergeben` und zählt durch (`x-2.png`). Ein Bild löschen ist Sache
des Nutzers — der Umschalter tut das nicht, auch nicht zum Aufräumen und auch nicht, um
Platz für ein neues Bild zu machen.

**Nach dem Lauf brauchst du KEINEN weiteren Aufruf.** Das Skript meldet alles selbst in seiner
eigenen Ausgabe: je Durchgang `N/N images saved`, danach die Liste `Bild(er):` (bei mehreren
Prompten `Bild(er) zu Durchgang 2/3  name.png`) mit Dateiname, Bytezahl und
**md5-Checksumme** pro Bild, und darunter `alle N Checksummen verschieden` oder
`WARNUNG: N Bild(er) mit gleicher Checksumme`, `WARNUNG: bestellt, aber nicht gefunden: …`
und am Ende `Fehlgeschlagene Durchgänge:`. Kein `ls`, kein `md5sum`, kein zweiter
`run_shell`.

**Zwei gleiche Checksummen = dasselbe Bild zweimal.** Das ist ein Fehler und gehört sofort
gemeldet.

**Das Bild selbst ansiehst du nicht.** Kein Bild lesen, kein Bild in den Chat stellen — der
Nutzer hat die Bilder längst gesehen, bevor du etwas zeigst. Ein Satz genügt: fertig oder
fehlgeschlagen, wie viele Bilder, und was die Checksummen sagen.

Falls das Skript meldet, dass der Modellserver **nicht** wieder läuft: das ist wichtiger als
das Bild — dem Nutzer sofort sagen, nicht noch einmal FLUX versuchen.
