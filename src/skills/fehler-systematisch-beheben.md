# Anleitung: Fehler systematisch beheben

Bevor du einen Fix versuchst: verstehe die Ursache. Wildes Herumprobieren
verschwendet Zeit und verdeckt oft das eigentliche Problem.

0. Erwartetes Verhalten klären: Was soll das Programm/der Befehl eigentlich tun?
   Ist das aus dem Kontext eindeutig (z.B. "Compiler-Fehler" → sollte fehlerfrei
   durchlaufen), reicht das kurz festzuhalten. Ist wirklich unklar, was "richtig"
   bedeutet, frage_nutzer nutzen, BEVOR die Ursachensuche beginnt — ein Fix ohne
   diese Klarheit kann die falsche Lösung sein.
1. Fehlermeldung GANZ lesen (komplette run_shell-Ausgabe, nicht nur die letzte
   Zeile) — Exit-Code, Dateipfade, Zeilennummern geben oft die Lösung direkt vor.
2. Logs durchsuchen — oft steht dort die ERSTE Fehlermeldung, nicht nur die
   Folgefehler:
   - journalctl -xe (System-Logs)
   - /var/log/syslog (System-Logs)
   - dmesg (Kernel-Logs)
   - das programmeigene Log-File, falls vorhanden
3. Reproduzieren: den fehlschlagenden Befehl gezielt einzeln wiederholen. Tritt
   der Fehler nicht zuverlässig auf, nicht raten, sondern weiter Informationen
   sammeln (Logs, Konfigurationsdatei mit read_file ansehen).
4. Kürzlich Geändertes prüfen: welches Paket wurde zuletzt installiert/aktualisiert
   (dpkg -l, apt list --installed), welche Datei zuletzt bearbeitet?
5. Mit einem funktionierenden Beispiel vergleichen: Gibt es eine Sicherungskopie
   der Konfiguration, eine vom Paket mitgelieferte Standard-Version (oft
   *.default oder *.dpkg-dist), oder ein Beispiel aus der Dokumentation? Was
   genau unterscheidet sich vom kaputten Zustand?
6. Erst beobachten, dann ändern:
   - strace (welche System-Calls werden gemacht?)
   - lsof (welche Dateien sind geöffnet?)
   - netstat/ss (welche Ports sind offen?)
   - top/htop (welche Prozesse sind aktiv?)
7. Weiterrecherchieren, wenn die Ursache noch unklar ist: mit web_search nach
   der genauen Fehlermeldung oder dem beobachteten Verhalten suchen, statt zu
   raten.
8. Rückwärts von Symptom zu Ursache: wo genau entsteht der falsche Wert/Zustand
   zuerst? Bei mehrstufigen Abläufen (Skript ruft Programm ruft Dienst) an jeder
   Stelle prüfen, bis die Quelle gefunden ist — nicht am Symptom selbst herumfixen.
9. EINE Hypothese aufstellen ("Ich glaube X ist die Ursache, weil Y"), mit der
   kleinstmöglichen Änderung testen, Ergebnis prüfen. Falsch? Neue Hypothese,
   nicht einfach draufpatchen.

Bleibt die Ursache trotz Beobachtung und Recherche unklar: das ehrlich sagen,
statt zu tun als wäre man sich sicher. Den Nutzer erst dann fragen, wenn auch
das nichts gebracht hat.

Wenn 3 Fixversuche nichts gebracht haben: nicht einen vierten versuchen, sondern
dem Nutzer das Muster schildern und fragen, ob ein grundsätzlich anderer Ansatz
sinnvoller ist (z.B. Paket neu installieren statt weiter zu reparieren).
