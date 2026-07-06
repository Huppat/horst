# Anleitung: Fehler systematisch beheben

Bevor du einen Fix versuchst: verstehe die Ursache. Wildes Herumprobieren
verschwendet Zeit und verdeckt oft das eigentliche Problem.

1. Fehlermeldung GANZ lesen (komplette run_shell-Ausgabe, nicht nur die letzte
   Zeile) — Exit-Code, Dateipfade, Zeilennummern geben oft die Lösung direkt vor.
2. Reproduzieren: den fehlschlagenden Befehl gezielt einzeln wiederholen. Tritt
   der Fehler nicht zuverlässig auf, erst mehr Informationen sammeln (Logs mit
   journalctl, Konfigurationsdatei mit read_file ansehen), nicht raten.
3. Kürzlich Geändertes prüfen: welches Paket wurde zuletzt installiert/aktualisiert
   (dpkg -l, apt list --installed), welche Datei zuletzt bearbeitet?
4. Rückwärts von Symptom zu Ursache: wo genau entsteht der falsche Wert/Zustand
   zuerst? Bei mehrstufigen Abläufen (Skript ruft Programm ruft Dienst) an jeder
   Stelle prüfen, bis die Quelle gefunden ist — nicht am Symptom selbst herumfixen.
5. EINE Hypothese aufstellen ("Ich glaube X ist die Ursache, weil Y"), mit der
   kleinstmöglichen Änderung testen, Ergebnis prüfen. Falsch? Neue Hypothese,
   nicht einfach draufpatchen.

Wenn 3 Fixversuche nichts gebracht haben: nicht einen vierten versuchen, sondern
dem Nutzer das Muster schildern und fragen, ob ein grundsätzlich anderer Ansatz
sinnvoller ist (z.B. Paket neu installieren statt weiter zu reparieren).
