//! Schrittplan-Mechanik für mehrschrittige Aufgaben.
//!
//! Kleine Modelle verlieren nach wenigen Werkzeug-Aufrufen das Ziel aus den Augen.
//! Über das Werkzeug `setze_plan` legt das Modell zu Beginn 2–10 kurze Schritte fest
//! und hakt sie im Verlauf ab. Der Runner injiziert den aktuellen Planstand bei JEDER
//! Modell-Anfrage als Erinnerung — der Plan kann also nicht aus dem Kontextfenster
//! oder der Aufmerksamkeit rutschen, egal wie lang der Task wird.

use serde_json::Value;

use super::Runner;

/// Obergrenzen: mehr als 10 Schritte sind kein Plan mehr, sondern ein Problem;
/// überlange Schritt-Texte werden gekappt.
const MAX_STEPS: usize = 10;
const STEP_MAX_CHARS: usize = 200;

/// Der aktuell gesetzte Arbeitsplan eines Tasks (lebt nur im Runner, task-gebunden).
#[derive(Debug, Clone)]
pub struct TaskPlan {
    steps: Vec<String>,
    /// 1-basiert; Schritte davor gelten als erledigt.
    current: usize,
}

impl TaskPlan {
    /// Der Planstand als Checkliste: erledigt ✔, aktueller Schritt →, Rest offen.
    pub fn render(&self) -> String {
        self.steps
            .iter()
            .enumerate()
            .map(|(i, step)| {
                let n = i + 1;
                let marker = if n < self.current {
                    "✔"
                } else if n == self.current {
                    "→"
                } else {
                    " "
                };
                format!("{marker} {n}. {step}")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Die Erinnerung, die bei jeder Modell-Anfrage mitgegeben wird.
    pub fn reminder(&self) -> String {
        format!(
            "Aktueller Arbeitsplan:\n{}\nArbeite den mit → markierten Schritt ab. Ist er \
            fertig, rufe setze_plan mit aktueller_schritt={} auf (gleiche Schritte). Weiche \
            nicht vom Plan ab, außer der Nutzer ändert die Aufgabe.",
            self.render(),
            self.current + 1
        )
    }
}

impl Runner {
    /// Handler für das Werkzeug `setze_plan`: Plan neu setzen oder Fortschritt melden.
    pub(super) fn execute_setze_plan(&mut self, args: &Value) -> String {
        let steps: Vec<String> = args["schritte"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.chars().take(STEP_MAX_CHARS).collect())
                    .take(MAX_STEPS)
                    .collect()
            })
            .unwrap_or_default();

        if steps.is_empty() {
            return "FEHLER: 'setze_plan' braucht 'schritte' als Liste mit mindestens einem \
                nicht-leeren Schritt."
                .to_string();
        }

        let current = args["aktueller_schritt"].as_u64().unwrap_or(1).max(1) as usize;

        // Zähler hinter dem letzten Schritt → Plan ist abgearbeitet.
        if current > steps.len() {
            self.current_plan = None;
            self.plan_mode_instruction = None;
            return "Plan abgeschlossen — alle Schritte erledigt. Fasse jetzt das Ergebnis \
                für den Nutzer zusammen."
                .to_string();
        }

        let plan = TaskPlan { steps, current };
        let rendered = plan.render();
        self.current_plan = Some(plan);
        self.plan_mode_instruction = None;
        format!("Plan gespeichert:\n{rendered}")
    }
}
