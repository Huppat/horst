# Anleitung: Code-Änderung mit Test absichern

Gilt, wenn an einem Code-Projekt des Nutzers geschrieben wird (nicht bei
normalen System-/Installationsaufgaben).

1. Prüfen, ob das Projekt schon Tests hat (z.B. `cargo test`, `npm test`,
   `pytest` — Ordnerstruktur/Konfigurationsdateien mit list_dir/read_file
   ansehen).
2. Hat das Projekt Tests: vor der Änderung kurz laufen lassen (Ausgangslage
   kennen), danach erneut — schlagen vorher grüne Tests jetzt fehl, ist
   das ein echtes Problem, kein Kollateralschaden ignorieren.
3. Für eine neue Funktion/einen Bugfix: wenn das Projekt bereits eine
   Testkultur hat, einen passenden Test mit ergänzen — sonst nicht
   ungefragt ein ganzes Test-Setup neu einführen.
4. Hat das Projekt KEINE Tests: nicht von sich aus ein Test-Framework
   einführen, das ist eine größere Entscheidung für den Nutzer. Stattdessen
   die Änderung so gut es geht manuell verifizieren (Befehl ausführen,
   Ausgabe prüfen).
5. Nie eine Änderung als "fertig" melden, ohne sie mindestens einmal
   tatsächlich ausgeführt/getestet zu haben.
