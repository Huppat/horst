# Anleitung: Fehler systematisch beheben

Erst die Ursache verstehen, dann fixen. Nicht herumprobieren.

0. Erwartetes Verhalten klären. Unklar, was "richtig" ist → frage_nutzer,
   BEVOR die Suche beginnt.
1. Fehlermeldung GANZ lesen (komplette Ausgabe, nicht nur die letzte Zeile):
   Exit-Code, Pfade, Zeilennummern.
2. Logs prüfen — dort steht oft der ERSTE Fehler: journalctl -xe,
   /var/log/syslog, dmesg, programmeigenes Log.
3. Reproduzieren: den fehlschlagenden Befehl einzeln wiederholen. Nicht
   zuverlässig reproduzierbar → weiter Informationen sammeln, nicht raten.
4. Kürzlich Geändertes prüfen: zuletzt installierte Pakete (dpkg -l), zuletzt
   bearbeitete Dateien.
5. Mit funktionierendem Beispiel vergleichen: Backup, *.default/*.dpkg-dist,
   Dokumentation.
6. Beobachten statt ändern: strace, lsof, ss, htop.
7. Ursache noch unklar → web_search mit der genauen Fehlermeldung.
8. Rückwärts vom Symptom zur Quelle: wo entsteht der falsche Zustand ZUERST?
   Nicht am Symptom herumfixen.
9. EINE Hypothese ("X ist die Ursache, weil Y"), kleinste Änderung, Ergebnis
   prüfen. Falsch → neue Hypothese, nicht draufpatchen.

Ursache bleibt unklar → ehrlich sagen, nicht Sicherheit vortäuschen.
Nach 3 erfolglosen Fixversuchen: anhalten, dem Nutzer das Muster schildern,
grundsätzlich anderen Ansatz vorschlagen.
