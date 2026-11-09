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

/// Der aktuell gesetzte Arbeitsplan eines Tasks. Wird zusätzlich in der Conversation
/// gespeichert, damit er eine Task-Grenze (z.B. eine automatische Fortsetzung) überlebt.
#[derive(Debug, Clone)]
pub struct TaskPlan {
    steps: Vec<String>,
    /// 1-basiert; Schritte davor gelten als erledigt.
    current: usize,
}

impl TaskPlan {
    /// Stellt einen gespeicherten Plan wieder her; `None`, wenn keiner hinterlegt ist
    /// oder der Zähler hinter dem letzten Schritt steht (= abgearbeitet).
    pub fn restore(steps: Vec<String>, current: usize) -> Option<Self> {
        if steps.is_empty() || current == 0 || current > steps.len() {
            return None;
        }
        Some(Self { steps, current })
    }

    pub fn steps(&self) -> &[String] {
        &self.steps
    }

    pub fn current(&self) -> usize {
        self.current
    }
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
            "Aktueller Arbeitsplan:\n{}\nArbeite den mit → markierten Schritt ab. ! Wichtig: \
            Danach setze_plan erneut aufrufen — mit aktueller_schritt={} und denselben \
            Schritten als Liste im Feld 'schritte'. Ohne 'schritte' wird der Aufruf abgelehnt. \
            Nicht vom Plan abweichen, außer der Nutzer ändert die Aufgabe.",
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
            self.persist_plan();
            return "Plan abgeschlossen — alle Schritte erledigt. Fasse jetzt das Ergebnis \
                für den Nutzer zusammen."
                .to_string();
        }

        let plan = TaskPlan { steps, current };
        let rendered = plan.render();
        self.current_plan = Some(plan);
        self.plan_mode_instruction = None;
        self.persist_plan();
        format!("Plan gespeichert:\n{rendered}")
    }

    /// Schreibt den aktuellen Planstand in die Conversation, damit ihn ein Folge-Task
    /// (etwa die automatische Fortsetzung) wieder aufnehmen kann.
    fn persist_plan(&self) {
        let Ok(mut c) = self.conv.lock() else {
            return;
        };
        match &self.current_plan {
            Some(p) => {
                c.plan_steps = p.steps().to_vec();
                c.plan_current = p.current();
            }
            None => {
                c.plan_steps.clear();
                c.plan_current = 0;
            }
        }
        let _ = c.save();
    }
}
