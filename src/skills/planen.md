# Anleitung: Große Aufgaben planen

Bei Aufgaben mit mehreren Dateien oder vielen Schritten:

1. Schreibe ZUERST eine Datei `plan.md` in den Projektordner mit:
   - **Ziel:** Ein Satz — was soll am Ende funktionieren?
   - **Schritte:** 2–8 nummerierte Schritte. Pro Schritt: welche Datei(en) angelegt
     oder geändert werden und mit welchem Befehl du prüfst, dass der Schritt
     funktioniert (ausführen, kompilieren, Testlauf).
2. Übernimm die Schritte mit setze_plan (gleiche Reihenfolge).
3. Arbeite Schritt für Schritt: erst die Dateien, dann SOFORT den Prüf-Befehl aus
   dem Plan ausführen. Fehler beheben, bevor du weitergehst.
4. Nach jedem erledigten Schritt: in plan.md ein ✔ vor den Schritt setzen
   (edit_file) und setze_plan mit dem nächsten aktueller_schritt aufrufen.
5. Am Ende: alle Prüf-Befehle noch einmal laufen lassen und dem Nutzer kurz melden,
   was entstanden ist.

Regeln:
- Kein Schritt ohne Prüf-Befehl.
- Wirkt ein Schritt zu groß, teile ihn in kleinere.
- plan.md ist die Wahrheit — bei Abweichungen zuerst plan.md anpassen.

## Wiederaufnahme nach Unterbrechung
Fragt der Nutzer "Wo waren wir?" oder wirkt der Kontext lückenhaft (z.B. nach
einer Verlaufs-Verdichtung): zuerst prüfen, ob im Projektordner eine plan.md
existiert (list_dir/read_file). Die ✔-Markierungen darin zeigen den echten
Stand — darauf stützen, statt zu raten oder den Nutzer alles neu erklären zu
lassen.
