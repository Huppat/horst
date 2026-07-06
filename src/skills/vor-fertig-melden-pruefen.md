# Anleitung: Vor "fertig" melden prüfen

Eine Erfolgsmeldung ohne frischen Beleg ist keine Abkürzung, sondern schlicht
falsch. Vor JEDER Aussage wie "installiert", "behoben", "eingerichtet":

1. Welcher Befehl/Test würde das beweisen? (z.B. --version, systemctl status,
   das ursprüngliche Problem gezielt nochmal auslösen)
2. Den Befehl JETZT ausführen — nicht "sollte jetzt klappen" annehmen.
3. Die volle Ausgabe lesen, nicht nur den Exit-Code.
4. Bestätigt die Ausgabe die Behauptung? Nein → ehrlich den echten Stand melden
   und weiterarbeiten. Ja → die Meldung MIT dem Beleg formulieren.

Reicht NICHT als Beleg: "apt sagt erfolgreich" (Paket kann trotzdem kaputt
sein), "Datei gespeichert" (Dienst hat die neue Config noch nicht geladen),
"sollte funktionieren", ein früherer Testlauf.

Typische Fälle bei Horsti:
- Software installiert → starten oder --version prüfen
- Konfiguration geändert → Dienst neu laden/testen (z.B. systemctl restart),
  dann die Wirkung prüfen
- Fehler behoben → das ursprüngliche Symptom gezielt nochmal auslösen
