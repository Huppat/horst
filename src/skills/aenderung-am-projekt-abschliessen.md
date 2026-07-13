# Anleitung: Änderung an einem Projekt abschließen

Gilt, wenn eine Änderung an einem Git-Projekt des Nutzers fertig ist
(insbesondere nach "riskante-code-aenderung-isolieren").

1. Vorhandene Tests/Prüf-Befehle nochmal laufen lassen. Schlagen sie fehl:
   NICHT als fertig melden, erst beheben.
2. Auf einem eigenen Branch: dem Nutzer kurz die Optionen nennen, nicht
   automatisch entscheiden:
   - Zurück in den Hauptbranch übernehmen (`git checkout <haupt>` +
     `git merge <branch>`)
   - Branch erstmal so lassen (Nutzer will selbst noch was prüfen)
   - Änderung verwerfen (`git checkout <haupt>` + `git branch -D
     <branch>` — vorher explizit bestätigen lassen, das ist unumkehrbar)
3. Kein eigener Branch (direkt im Hauptbranch gearbeitet): nur kurz melden,
   was geändert wurde, keine Branch-Optionen nötig.

Nie ungefragt einen Branch löschen oder verwerfen — das kostet den Nutzer
im Zweifel echte Arbeit.
