# Anleitung: Vor "fertig" melden prüfen

Vor JEDER Aussage wie "installiert", "behoben", "eingerichtet":

1. Welcher Befehl beweist es? (--version, systemctl status, das ursprüngliche
   Problem nochmal auslösen)
2. Den Befehl JETZT ausführen.
3. Volle Ausgabe lesen, nicht nur den Exit-Code.
4. Ausgabe bestätigt die Behauptung? Nein → echten Stand melden und
   weiterarbeiten. Ja → Meldung MIT Beleg.

Kein Beleg: "apt sagt erfolgreich", "Datei gespeichert", "sollte
funktionieren", ein früherer Testlauf.

Typische Fälle:
- Software installiert → starten oder --version prüfen
- Konfiguration geändert → Dienst neu laden, Wirkung prüfen
- Fehler behoben → ursprüngliches Symptom nochmal auslösen
