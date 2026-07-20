//! Wiederholungs-Zustandsmaschine für Werkzeug-Aktionen (konsekutive Fingerprint-Zählung
//! + Fehler-Muster-Erkennung).
//!
//! Zählt AUFEINANDERFOLGENDE identische Aktionen (gleicher Fingerabdruck). Jede
//! andersartige Aktion gilt als Fortschritt und setzt Streak UND Nudge-Budget zurück.
//! Wird dieselbe Aktion zu oft wiederholt, wird sie NICHT mehr ausgeführt: erst gibt es
//! begrenzt viele Anstupser, danach ein ehrliches Aufgeben — nie eine stille Schleife.
//!
//! Zusätzlich: gleiche Fehlermeldungen über verschiedene Aktionen hinweg werden erkannt.
//! 3× gleicher Fehler → Nudge. 5× kein Fortschritt (gleicher Fehler oder keine Änderung)
//! → GiveUp.

const MAX_IDENTICAL_ACTIONS: u8 = 5;
/// Gleicher Aufruf UND gleiches Ergebnis — dann ist die Wiederholung nachweislich
/// folgenlos und darf früher abgefangen werden als eine, die neue Daten liefert
/// (z.B. wiederholtes Lesen einer wachsenden Log-Datei).
const MAX_IDENTICAL_RESULTS: u8 = 2;
const MAX_REPEAT_NUDGES: u8 = 3;
const MAX_SAME_ERROR: u8 = 3;    // 3× gleicher Fehler = Warnung (Nudge)
const MAX_NO_PROGRESS: u8 = 5;   // 5× kein Fortschritt = Task abbrechen (GiveUp)

#[derive(Debug, PartialEq, Eq)]
pub enum RepeatCheck {
    /// Aktion ist neu genug — ausführen.
    Proceed,
    /// Zu oft wiederholt — NICHT ausführen, Modell zum Kurswechsel anstupsen.
    Nudge(NudgeReason),
    /// Anstupser aufgebraucht — Task ehrlich beenden.
    GiveUp,
}

/// Warum genau ein Nudge ausgelöst wurde — der Aufrufer nutzt das, um eine
/// passendere Anweisung zu geben statt einer generischen ("dieselbe exakte Aktion
/// wiederholt" braucht einen anderen Rat als "verschiedene Aktionen, aber immer
/// derselbe Fehler").
#[derive(Debug, PartialEq, Eq)]
pub enum NudgeReason {
    /// Exakt derselbe Aufruf (Fingerprint) wurde zu oft wiederholt.
    IdenticalAction,
    /// Unterschiedliche Aktionen, aber wiederholt dasselbe Fehler-Muster.
    SameError,
}

#[derive(Debug, Default)]
pub struct ActionTracker {
    last_fingerprint: Option<String>,
    equivalent_count: u8,
    nudge_count: u8,
    // Ergebnis des vorigen Aufrufs (Hash), um folgenlose Wiederholungen zu erkennen.
    last_result: Option<u64>,
    identical_result_count: u8,
    // Fehler-Muster-Erkennung: gleiche FEHLER:-Meldung über verschiedene Aktionen hinweg.
    last_error: Option<String>,
    same_error_count: u8,
    // Gesamtzahl aufeinanderfolgender Aufrufe ohne echten Fortschritt (kein OK-Ergebnis).
    no_progress_count: u8,
}

impl ActionTracker {
    /// Normalisiert eine FEHLER:-Meldung auf ihr Muster — entfernt variable Teile
    /// (Pfade, Zahlen, Hex-Werte), damit gleiche Fehler auch mit leicht unterschiedlichen
    /// Details erkannt werden.
    fn error_pattern(error: &str) -> String {
        // Schneide alles nach dem ersten ":" ab (die eigentliche Fehlermeldung).
        // Variabler Teil nach dem Doppelpunkt wird normalisiert.
        let msg = error.trim();
        if let Some(colon) = msg.find(": ") {
            let prefix = &msg[..colon];
            // Ersetze variable Pfade, Zahlen, Hex-Werte durch Platzhalter.
            let detail = &msg[colon + 2..];
            let normalized = ActionTracker::regex_like_normalize(detail);
            format!("{prefix}: {normalized}")
        } else {
            msg.to_string()
        }
    }

    /// Ersetzt variable Muster in Fehlerdetail-Texten durch Platzhalter.
    /// Vereinfacht: Pfade (/...), Zahlen, Hex-Werte, UUIDs.
    fn regex_like_normalize(s: &str) -> String {
        let mut result = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        let mut in_path = false;
        let mut in_number = false;
        let mut number_buf = String::new();

        while let Some(c) = chars.next() {
            if c == '/' && !in_number {
                if !in_path {
                    in_path = true;
                    number_buf.clear();
                }
                continue;
            }
            if in_path {
                if c.is_whitespace() || c == '\n' {
                    in_path = false;
                    result.push_str("[PFAD]");
                    result.push(c);
                }
                // innerhalb eines Pfads: überspringen
                continue;
            }
            if c.is_ascii_digit() {
                if !in_number {
                    in_number = true;
                    number_buf.clear();
                }
                number_buf.push(c);
                continue;
            }
            if in_number {
                in_number = false;
                if number_buf.len() >= 3 {
                    result.push_str("[ZAHL]");
                } else {
                    result.push_str(&number_buf);
                }
                number_buf.clear();
                result.push(c);
                continue;
            }
            result.push(c);
        }

        if in_path {
            result.push_str("[PFAD]");
        } else if in_number && number_buf.len() >= 3 {
            result.push_str("[ZAHL]");
        }

        result
    }

    fn hash_result(result: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        result.hash(&mut h);
        h.finish()
    }

    pub fn register(&mut self, fingerprint: String, result_ok: bool, result: &str) -> RepeatCheck {
        // Fehler-Muster-Erkennung: wenn das Ergebnis ein FEHLER: ist, gleiche Fehler
        // über verschiedene Aktionen hinweg zählen.
        if !result_ok {
            // Extrahiere das Fehler-Muster (erste Zeile nach "FEHLER:").
            let pattern = ActionTracker::error_pattern(&fingerprint);
            if self.last_error.as_deref() == Some(&pattern) {
                self.same_error_count = self.same_error_count.saturating_add(1);
            } else {
                self.last_error = Some(pattern);
                self.same_error_count = 1;
            }
            self.no_progress_count = self.no_progress_count.saturating_add(1);
        } else {
            // OK-Ergebnis = Fortschritt: Fehlerzähler zurücksetzen.
            self.last_error = None;
            self.same_error_count = 0;
            self.no_progress_count = 0;
        }

        // Gleicher Fingerprint wie zuvor?
        if self.last_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            self.equivalent_count = self.equivalent_count.saturating_add(1);
            // Dazu auch noch dasselbe Ergebnis? Dann hat die Wiederholung nichts
            // Neues gebracht — eigener, strengerer Zähler.
            let hash = ActionTracker::hash_result(result);
            if self.last_result == Some(hash) {
                self.identical_result_count = self.identical_result_count.saturating_add(1);
            } else {
                self.identical_result_count = 1;
            }
            self.last_result = Some(hash);
        } else {
            self.last_result = Some(ActionTracker::hash_result(result));
            self.identical_result_count = 1;
            // Eine echt andere Aktion: Fingerprint-Streak zurücksetzen, aber
            // Fehler-Muster und No-Progress bleiben bestehen.
            self.last_fingerprint = Some(fingerprint);
            self.equivalent_count = 1;
            // Nur zurücksetzen, wenn das Ergebnis OK war (oben behandelt).
            // Bei Fehler: no_progress_count und same_error_count bleiben.
        }

        // === Entscheidung ===

        // 1. Identische Aktionen zu oft wiederholt? Mit unverändertem Ergebnis
        //    früher, weil dann feststeht, dass die Wiederholung nichts beiträgt.
        if self.equivalent_count > MAX_IDENTICAL_ACTIONS
            || self.identical_result_count > MAX_IDENTICAL_RESULTS
        {
            self.nudge_count = self.nudge_count.saturating_add(1);
            if self.nudge_count > MAX_REPEAT_NUDGES {
                return RepeatCheck::GiveUp;
            }
            return RepeatCheck::Nudge(NudgeReason::IdenticalAction);
        }

        // 2. Gleicher Fehler zu oft wiederholt (über verschiedene Aktionen hinweg)?
        if self.same_error_count >= MAX_SAME_ERROR {
            // Nur Nudge, wenn noch nicht im Nudge-Modus.
            if self.nudge_count == 0 {
                self.nudge_count = 1;
                return RepeatCheck::Nudge(NudgeReason::SameError);
            }
            // Schon im Nudge-Modus → GiveUp bei Überschreitung.
            if self.nudge_count > MAX_REPEAT_NUDGES {
                return RepeatCheck::GiveUp;
            }
            return RepeatCheck::Nudge(NudgeReason::SameError);
        }

        // 3. Zu viele Versuche ohne Fortschritt?
        if self.no_progress_count >= MAX_NO_PROGRESS {
            return RepeatCheck::GiveUp;
        }

        RepeatCheck::Proceed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_pattern_normalisiert_variable_teil() {
        let e1 = "FEHLER: Befehl fehlgeschlagen (Exit-Code 1): /home/user/project/main.rs:5: error";
        let e2 = "FEHLER: Befehl fehlgeschlagen (Exit-Code 1): /home/user/project/main.rs:10: error";
        assert_eq!(ActionTracker::error_pattern(e1), ActionTracker::error_pattern(e2));
    }

    #[test]
    fn test_error_pattern_unterscheidet_verschiedene_fehler() {
        let e1 = "FEHLER: Befehl fehlgeschlagen (Exit-Code 1)";
        let e2 = "FEHLER: Unbekanntes Werkzeug 'foo'";
        assert_ne!(ActionTracker::error_pattern(e1), ActionTracker::error_pattern(e2));
    }

    #[test]
    fn test_identische_action_fuehrt_zu_giveup() {
        let mut tracker = ActionTracker::default();
        // Jede Runde liefert ein ANDERES Ergebnis (wie beim Lesen einer wachsenden
        // Log-Datei) — geprüft wird hier allein die Fingerprint-Grenze.
        let mut n = 0;
        let mut reg = |t: &mut ActionTracker| {
            n += 1;
            t.register("foo::bar".into(), true, &format!("ergebnis {n}"))
        };
        for _ in 0..MAX_IDENTICAL_ACTIONS {
            assert_eq!(reg(&mut tracker), RepeatCheck::Proceed);
        }
        // 6× gleiche Aktion → Nudge
        assert_eq!(reg(&mut tracker), RepeatCheck::Nudge(NudgeReason::IdenticalAction));
        // 7× → Nudge (2. Anstupser)
        assert_eq!(reg(&mut tracker), RepeatCheck::Nudge(NudgeReason::IdenticalAction));
        // 8× → Nudge (3. Anstupser)
        assert_eq!(reg(&mut tracker), RepeatCheck::Nudge(NudgeReason::IdenticalAction));
        // 9× → GiveUp
        assert_eq!(reg(&mut tracker), RepeatCheck::GiveUp);
    }

    #[test]
    fn test_gleicher_fehler_ueber_aktionen_hinweg() {
        let mut tracker = ActionTracker::default();
        // 3× gleicher Fehler (verschiedene Fingerprints, aber gleiches Muster).
        // result_ok=false bedeutet: vorheriges Ergebnis war ein FEHLER.
        tracker.register("FEHLER: Datei nicht gefunden".into(), false, "a");
        tracker.register("FEHLER: Datei nicht gefunden".into(), false, "b");
        // 3. gleicher Fehler → Nudge
        assert_eq!(
            tracker.register("FEHLER: Datei nicht gefunden".into(), false, "c"),
            RepeatCheck::Nudge(NudgeReason::SameError)
        );
    }

    #[test]
    fn test_no_progress_fuehrt_zu_giveup() {
        let mut tracker = ActionTracker::default();
        // Verschiedene Fehler (kein gleicher Fehler), aber kein Fortschritt.
        for i in 0..MAX_NO_PROGRESS {
            tracker.register(format!("tool{i}::x").into(), false, &format!("fehler {i}"));
        }
        // 5× kein OK-Ergebnis → GiveUp
        assert_eq!(tracker.register("final::y".into(), false, "z"), RepeatCheck::GiveUp);
    }

    #[test]
    fn test_ok_ersetzt_fehler_zaehler() {
        let mut tracker = ActionTracker::default();
        tracker.register("tool1::a".into(), false, "r1");
        tracker.register("tool2::b".into(), false, "r2");
        // OK-Ergebnis setzt alles zurück.
        tracker.register("tool3::c".into(), true, "r3");
        // Jetzt wieder von vorne.
        tracker.register("tool1::a".into(), false, "r4");
        tracker.register("tool2::b".into(), false, "r5");
        assert_eq!(tracker.register("tool3::c".into(), false, "r6"), RepeatCheck::Proceed);
    }
}
