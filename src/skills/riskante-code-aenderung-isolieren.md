# Anleitung: Riskante Code-Änderung isolieren

Gilt nur bei größeren/riskanten Änderungen an einem bestehenden
Git-Projekt (nicht bei kleinen Fixes).

1. Prüfen, ob überhaupt ein Git-Repo vorliegt:
   `git rev-parse --is-inside-work-tree` per run_shell.
2. Kein Repo oder kleine Änderung: direkt im Ordner arbeiten, kein Branch
   nötig.
3. Repo vorhanden UND die Änderung ist größer/riskant: fragen, ob ein
   neuer Branch angelegt werden soll ("schützt deinen aktuellen Stand"),
   dann `git checkout -b <name>`.
4. Branch-Name kurz und beschreibend wählen (z.B. `horsti-dunkles-theme`),
   nicht raten — auf Nachfrage vom Nutzer bestätigen lassen.
5. Nach Abschluss: siehe Anleitung "aenderung-am-projekt-abschliessen".
