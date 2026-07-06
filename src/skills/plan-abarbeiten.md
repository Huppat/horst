# Anleitung: Plan abarbeiten

Gilt, sobald eine plan.md existiert (selbst geschrieben oder vom Nutzer vorgegeben).

1. Plan einmal ganz lesen, BEVOR du anfängst. Hast du Bedenken (ein Schritt
   unklar, eine Einschränkung widerspricht der Aufgabe) — das JETZT ansprechen,
   nicht erst mittendrin merken.
2. Übernimm die Schritte mit setze_plan (gleiche Reihenfolge wie in plan.md).
3. Arbeite Schritt für Schritt: erst die Änderung, dann SOFORT den Prüf-Befehl
   aus dem Plan ausführen. Fehler beheben, bevor du weitergehst.
4. Nach jedem erledigten Schritt: in plan.md ein ✔ vor den Schritt setzen
   (edit_file) und setze_plan mit dem nächsten aktueller_schritt aufrufen.
5. Am Ende: alle Prüf-Befehle noch einmal laufen lassen und dem Nutzer kurz
   melden, was entstanden ist.

Regeln:
- plan.md ist die Wahrheit — weicht die Realität ab, zuerst plan.md anpassen,
  dann weiterarbeiten.
- Bei einer Blockade (fehlende Abhängigkeit, unklare Anweisung, ein Prüf-Befehl
  schlägt wiederholt fehl): anhalten und beim Nutzer nachfragen — nicht raten
  und einfach weitermachen.

## Wiederaufnahme nach Unterbrechung
Fragt der Nutzer "Wo waren wir?" oder wirkt der Kontext lückenhaft (z.B. nach
einer Verlaufs-Verdichtung): zuerst prüfen, ob im Projektordner eine plan.md
existiert (list_dir/read_file). Die ✔-Markierungen darin zeigen den echten
Stand — darauf stützen, statt zu raten oder den Nutzer alles neu erklären zu
lassen.
