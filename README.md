# Horsti — dein Linux-Assistent

Horsti ist ein KI-Assistent, der direkt auf deinem Linux-Rechner läuft. Du schreibst ihm in
normaler Sprache, was du willst, und er erledigt es selbst: Programme installieren, Dateien
bearbeiten, das System einrichten, im Netz suchen, Programme fernsteuern — alles über einen
Chat, ohne dass du selbst Kommandozeilen-Befehle kennen musst.

Horsti richtet sich vor allem an Einsteiger: kurze, einfache Antworten, kein Fachjargon, und er
gibt nicht auf, wenn der erste Versuch nicht klappt.

## Was Horsti kann

**Programme und Befehle ausführen**
Installiert Software, startet Programme, richtet Dienste ein (z.B. eine Firewall, eine
Netzwerkfreigabe). Bei wichtigen Befehlen (Software entfernen, Systemeinstellungen ändern)
fragt er vorher nach.

**Passwörter sicher setzen**
Muss ein Befehl ein Passwort abfragen (z.B. beim Einrichten einer Freigabe), öffnet Horsti ein
echtes Terminal-Fenster, in dem *du* selbst tippst — dein Passwort sieht nur du, nie der Chat
oder ein Protokoll.

**Dateien und Ordner**
Lesen, schreiben, gezielt bearbeiten, durchsuchen (nach Name oder Inhalt) — auch in großen
Projekten.

**Andere Programme fernsteuern**
Horsti kann Fenster anderer Programme lesen (welche Knöpfe und Felder gibt es gerade?),
Knöpfe klicken und Text in Felder eintragen — nützlich, um grafische Programme zu bedienen, die
selbst keine Kommandozeile haben.

**Im Internet suchen**
Sucht aktuelle Informationen, öffnet und liest Webseiten, folgt Links, lädt Bilder herunter.

**System steuern**
Kann über D-Bus mit Linux-Systemdiensten sprechen (z.B. Lautstärke, Netzwerk, Benachrichtigungen)
und laufende Hintergrundprozesse auflisten oder beenden.

**Sich Dinge merken**
Wichtige Infos über dich oder dein System (z.B. "ich nutze Linux Mint", "meine Grafikkarte ist
eine RTX 4070") merkt sich Horsti dauerhaft und ruft sie bei Bedarf wieder ab — du musst nichts
zweimal erklären.

**Nachfragen statt raten**
Ist unklar, welche Datei oder welches Programm gemeint ist, oder geht es um etwas, das sich
nicht rückgängig machen lässt (löschen, überschreiben, deinstallieren), fragt Horsti erst nach,
statt zu raten.

## Wie du ihn benutzt

Einfach im Chat-Fenster schreiben, was du willst — normale Sätze reichen:

- "Installier mir GIMP."
- "Wie viel Speicherplatz habe ich noch frei?"
- "Richte eine Netzwerkfreigabe für meinen Downloads-Ordner ein."
- "Ändere in der Datei config.txt den Port von 8080 auf 9090."
- "Was ist neu in der letzten Ubuntu-Version?"

Bei größeren oder heiklen Aktionen meldet sich Horsti vorher und erklärt, was er vorhat.

## Voraussetzungen

Horsti braucht eine KI im Hintergrund — entweder ein lokal laufendes Sprachmodell (kein
Internet nötig, läuft komplett auf deinem Rechner) oder einen Cloud-Anbieter wie OpenRouter
(braucht einen API-Schlüssel). Die Einstellung dafür findest du in den Optionen der App.

## Grenzen

Horsti ist noch in aktiver Entwicklung. Er nutzt teils vergleichsweise kleine, lokale KI-Modelle,
die gelegentlich Fehler machen — dagegen gibt es eingebaute Sicherheitsnetze (Nachfragen bei
Unklarheit, Wiederholungsversuche, ehrliches Eingeständnis, wenn etwas nicht sicher geklappt
hat), aber hundertprozentig fehlerfrei ist er nicht. Bei wichtigen Systemänderungen lohnt sich
ein kurzer Blick, was genau passiert ist.
