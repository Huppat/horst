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

    /// Die Schritte, die ein Sprung des Zählers von `vorher` auf `nachher` mit abhakt —
    /// alle Nummern von `vorher` bis `nachher - 1`. Der Zähler ist 1-basiert und nennt den
    /// nächsten offenen Schritt, deshalb ist `vorher` selbst noch offen und `nachher` schon
    /// abgehakt. Nummern außerhalb der Liste fallen weg.
    ///
    /// Grund: das Modell erledigt oft mehrere Schritte in einem Arbeitsgang und stellt den
    /// Zähler dann in einem Sprung weiter (live gesehen am 15.12.2026: 8-Schritte-Plan,
    /// Zähler 5 → 9). Ohne die Spanne meldete die Oberfläche genau einen fertigen Schritt
    /// und gleichzeitig „Plan fertig".
    pub fn abgehakte_schritte(&self, vorher: usize, nachher: usize) -> Vec<(usize, String)> {
        (vorher..nachher)
            .filter(|n| *n >= 1 && *n <= self.steps.len())
            .map(|n| (n, self.steps[n - 1].clone()))
            .collect()
    }

    /// Die abgehakten Schritte als Komma-Aufzählung für den Werkzeug-Answer.
    fn aufzahlung(schritte: &[(usize, String)]) -> String {
        schritte
            .iter()
            .map(|(n, text)| format!("{n}. {text}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Die Erinnerung, die bei jeder Modell-Anfrage mitgegeben wird.
    pub fn reminder(&self) -> String {
        format!(
            "Aktueller Arbeitsplan:\n{}\nArbeite den mit → markierten Schritt ab. ! Wichtig: \
            Danach setze_plan erneut aufrufen — mit aktueller_schritt={} und denselben \
            Schritten als Liste im Feld 'schritte'. Ohne 'schritte' wird der Aufruf abgelehnt. \
            Ist ALLES erledigt, ist aktueller_schritt={} (Anzahl + 1) — nur dann gilt der Plan \
            als abgeschlossen. Nicht vom Plan abweichen, außer der Nutzer ändert die Aufgabe.",
            self.render(),
            self.current + 1,
            self.steps.len() + 1
        )
    }

    /// Liefert die Nummer des Schritts, den der Antworttext als erledigt **nannt** — rein
    /// mechanisch, kein Verstehen: entweder taucht `Schritt <N>` mit einer gültigen Nummer
    /// auf, oder der gespeicherte Schritt-Text selbst. Schritte vor `current` sind schon
    /// abgehakt und zählen nicht noch einmal.
    ///
    /// Grund: live beobachtet am 2026-11-22 (Minigolf-Task, neun Stunden für eine halbe
    /// Stunde Arbeit) — das Modell sagte bei jedem fertigen Schritt, dass der Schritt
    /// fertig ist, hat den Plan aber nie nachgezogen. `current` blieb auf 1 stehen, und
    /// `plan_unfinished` (mod.rs) treibt deshalb jede fertige Antwort zurück ins
    /// Weitermachen.
    pub fn fertig_genannter_schritt(&self, text: &str) -> Option<usize> {
        let klein = text.to_lowercase();

        if let Some(pos) = klein.find("schritt") {
            let rest = klein[pos + "schritt".len()..].trim_start();
            let ziffern: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = ziffern.parse::<usize>() {
                if (self.current..=self.steps.len()).contains(&n) {
                    return Some(n);
                }
            }
        }

        for (i, step) in self.steps.iter().enumerate() {
            let n = i + 1;
            if n < self.current {
                continue;
            }
            let wort = step.to_lowercase();
            if wort.chars().count() >= 12 && klein.contains(&wort) {
                return Some(n);
            }
        }
        None
    }
}

impl Runner {
    /// Handler für das Werkzeug `setze_plan`: Plan neu setzen oder Fortschritt melden.
    /// Zurückgegeben wird der Answer für das Modell **und** die Liste der Schritte, die
    /// dieser Aufruf abgehakt hat — die braucht der Runner für die Fortschrittsmeldung an
    /// die Oberfläche, damit ein Sprung des Zählers nicht als ein einzelner fertiger
    /// Schritt erscheint.
    pub(super) fn execute_setze_plan(
        &mut self,
        args: &Value,
        vorher: Option<usize>,
    ) -> (String, Vec<(usize, String)>) {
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
            return (
                "FEHLER: 'setze_plan' braucht 'schritte' als Liste mit mindestens einem \
                nicht-leeren Schritt."
                    .to_string(),
                Vec::new(),
            );
        }

        // Ohne ausdrücklichen Zähler würde der Plan still auf Schritt 1 zurückspringen —
        // genau der Fall, in dem ein nachgezogener Plan wieder verloren geht.
        if args.get("aktueller_schritt").is_none() {
            return (
                "FEHLER: 'setze_plan' braucht das Feld 'aktueller_schritt' (Nummer des                 nächsten offenen Schritts; Anzahl + 1, wenn alles erledigt ist)."
                    .to_string(),
                Vec::new(),
            );
        }
        let current = args["aktueller_schritt"].as_u64().unwrap_or(1).max(1) as usize;

        // Der Plan VOR diesem Aufruf: nur er kennt die Schritttexte, die dieser Aufruf
        // abhakt. Eine andere Schrittliste ist ein neues Setzen — daraus wird keine
        // Abhak-Spanne.
        let alter_plan = self.current_plan.clone();
        let gleiche_liste = alter_plan
            .as_ref()
            .map(|p| p.steps() == steps.as_slice())
            .unwrap_or(false);

        // Ein neu gesetzter Plan ist ein neuer Stand — die bisherigen Mahnungen gelten nicht mehr.
        self.plan_nachzug_erfolgt.clear();

        // Zähler hinter dem letzten Schritt → Plan ist abgearbeitet.
        if current > steps.len() {
            let abgehakt = match (vorher, gleiche_liste) {
                (Some(v), true) => alter_plan
                    .as_ref()
                    .map(|p| p.abgehakte_schritte(v, steps.len() + 1))
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            self.current_plan = None;
            self.plan_mode_instruction = None;
            self.persist_plan();
            // Ein Sprung, der den Plan schließt, hat die übersprungenen Schritte mit
            // erledigt erklärt — sie werden namentlich genannt, damit das Modell denselben
            // Stand sieht wie der Nutzer.
            let zusatz = if abgehakt.len() > 1 {
                format!(
                    " Davon {} Schritte in diesem Aufruf abgehakt: {}.",
                    abgehakt.len(),
                    TaskPlan::aufzahlung(&abgehakt)
                )
            } else {
                String::new()
            };
            return (
                format!(
                    "Plan abgeschlossen — alle Schritte erledigt.{zusatz} Fasse jetzt das \
                    Ergebnis für den Nutzer zusammen."
                ),
                abgehakt,
            );
        }

        let abgehakt = match (vorher, gleiche_liste) {
            (Some(v), true) => alter_plan
                .as_ref()
                .map(|p| p.abgehakte_schritte(v, current))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let plan = TaskPlan { steps, current };
        let rendered = plan.render();
        self.current_plan = Some(plan);
        self.plan_mode_instruction = None;
        self.persist_plan();
        if abgehakt.len() > 1 {
            let von = abgehakt.first().map(|(n, _)| *n).unwrap_or(current);
            let bis = abgehakt.last().map(|(n, _)| *n).unwrap_or(current);
            (
                format!(
                    "Plan fortgeschrieben: Schritte {von}–{bis} abgehakt ({}). Nächster \
                    offener Schritt: {current}.\n{rendered}",
                    TaskPlan::aufzahlung(&abgehakt)
                ),
                abgehakt,
            )
        } else {
            (format!("Plan gespeichert:\n{rendered}"), abgehakt)
        }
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
