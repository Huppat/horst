//! Wiederholungs-Zustandsmaschine für Werkzeug-Aktionen (konsekutive Fingerprint-Zählung).
//!
//! Zählt AUFEINANDERFOLGENDE identische Aktionen (gleicher Fingerabdruck). Jede
//! andersartige Aktion gilt als Fortschritt und setzt Streak UND Nudge-Budget zurück.
//! Wird dieselbe Aktion zu oft wiederholt, wird sie NICHT mehr ausgeführt: erst gibt es
//! begrenzt viele Anstupser, danach ein ehrliches Aufgeben — nie eine stille Schleife.

const MAX_IDENTICAL_ACTIONS: u8 = 5;
const MAX_REPEAT_NUDGES: u8 = 3;

#[derive(Debug, PartialEq, Eq)]
pub enum RepeatCheck {
    /// Aktion ist neu genug — ausführen.
    Proceed,
    /// Zu oft wiederholt — NICHT ausführen, Modell zum Kurswechsel anstupsen.
    Nudge,
    /// Anstupser aufgebraucht — Task ehrlich beenden.
    GiveUp,
}

#[derive(Debug, Default)]
pub struct ActionTracker {
    last_fingerprint: Option<String>,
    equivalent_count: u8,
    nudge_count: u8,
}

impl ActionTracker {
    pub fn register(&mut self, fingerprint: String) -> RepeatCheck {
        if self.last_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            self.equivalent_count = self.equivalent_count.saturating_add(1);
        } else {
            // Eine echt andere Aktion heißt Fortschritt: Streak und Nudge-Budget frisch.
            self.last_fingerprint = Some(fingerprint);
            self.equivalent_count = 1;
            self.nudge_count = 0;
        }

        if self.equivalent_count <= MAX_IDENTICAL_ACTIONS {
            return RepeatCheck::Proceed;
        }

        self.nudge_count = self.nudge_count.saturating_add(1);
        if self.nudge_count > MAX_REPEAT_NUDGES {
            RepeatCheck::GiveUp
        } else {
            RepeatCheck::Nudge
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ActionTracker, RepeatCheck, MAX_IDENTICAL_ACTIONS, MAX_REPEAT_NUDGES};

    #[test]
    fn identical_streak_leads_to_nudges_then_give_up() {
        let mut t = ActionTracker::default();
        for _ in 0..MAX_IDENTICAL_ACTIONS {
            assert_eq!(t.register("same".to_string()), RepeatCheck::Proceed);
        }
        for _ in 0..MAX_REPEAT_NUDGES {
            assert_eq!(t.register("same".to_string()), RepeatCheck::Nudge);
        }
        assert_eq!(t.register("same".to_string()), RepeatCheck::GiveUp);
    }

    #[test]
    fn different_action_resets_streak_and_nudge_budget() {
        let mut t = ActionTracker::default();
        for _ in 0..MAX_IDENTICAL_ACTIONS {
            t.register("a".to_string());
        }
        assert_eq!(t.register("a".to_string()), RepeatCheck::Nudge);
        // Kurswechsel → alles frisch.
        assert_eq!(t.register("b".to_string()), RepeatCheck::Proceed);
        for _ in 0..MAX_IDENTICAL_ACTIONS - 1 {
            assert_eq!(t.register("b".to_string()), RepeatCheck::Proceed);
        }
        assert_eq!(t.register("b".to_string()), RepeatCheck::Nudge);
    }

    #[test]
    fn alternating_actions_never_trigger() {
        let mut t = ActionTracker::default();
        for i in 0..50 {
            let fp = if i % 2 == 0 { "a" } else { "b" };
            assert_eq!(t.register(fp.to_string()), RepeatCheck::Proceed);
        }
    }
}
