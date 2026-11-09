//! Warteschleife vor der Modell-Anfrage, solange ein FLUX-Lauf den Text-Server stoppt.
//!
//! Der FLUX-Umschalter fährt den Text-Server herunter, rechnet das Bild und startet ihn
//! danach wieder. Startet das Modell ihn im Hintergrund (Horst trennt jeden Befehl mit `&`
//! ab), denkt Horst weiter, während der Server tot ist: die nächste Anfrage geht an
//! 127.0.0.1:8080, findet nichts, und der Task endet mit „Interner Fehler", obwohl FLUX
//! längst durchrechnet (9.11.2026, 0.1.259: FLUX fertig 00:14:46, Task tot 00:09:26).
//!
//! Die Schleife wartet, bis der Lauf wirklich fertig ist — die im Skript berechnete Dauer
//! ist nur die Ansage dafür, kein Budget. Abbruch bleibt jederzeit möglich.
//!
//! Keine eigene Zeituhr dafür: das Skript beendet einen echten Hänger selbst (seine
//! Stillstandsuhr) und schreibt dabei seine Fertigmeldung. Horst gibt also nie von allein auf,
//! nachdem er einmal zu warten angefangen hat.

use std::time::{Duration, Instant};

use tracing::{info, warn};

use super::Runner;
use crate::flux_lauf::lauf_laeuft;
use crate::ipc::BackendMsg;

/// Nachschauen, ob der Lauf fertig ist — derselbe Takt, mit dem auch der Umschalter selbst
/// auf seinen Server wartet.
const TAKT_SEKUNDEN: u64 = 2;
/// Nur alle so vielen Sekunden eine neue Zeile in der Oberfläche — die wartet mit, aber sie
/// soll nicht jede Sekunde neu vollgeschrieben werden.
const MELDE_ABSTAND_SEKUNDEN: u64 = 30;

impl Runner {
    /// Warten, bis ein laufender FLUX-Umschalter-Lauf fertig ist.
    ///
    /// Steht kein Lauf fest, ist die Antwort sofort da — für alle anderen Tasks ändert sich
    /// nichts. Ebenso sofort: antwortet der Server, gibt es nichts abzuwarten (ein alter,
    /// unvollendeter Log darf keine Anfrage aufhalten).
    pub(super) async fn warten_auf_flux_lauf(&mut self) {
        let Some(lauf) = lauf_laeuft() else {
            return;
        };
        if self.client.server_erreichenbar().await {
            return;
        }

        let ansage = lauf.erwartete_ansage();
        let start = Instant::now();
        info!(
            "FLUX-Lauf {} läuft noch (Ansage {ansage}) — Modell-Anfrage wird zurückgestellt",
            lauf.stamp
        );
        self.meldung_warten(&match ansage.is_empty() {
            true => "FLUX rechnet noch. Ich warte, bis der Text-Server wieder da ist.".to_string(),
            false => format!(
                "FLUX rechnet noch (Ansage {ansage}). Ich warte, bis der Text-Server wieder da ist."
            ),
        });

        let mut letzte_meldung = Instant::now();
        loop {
            // Der Nutzer-Abbruch beendet auch das Warten — sonst hinge der Task nach dem
            // Stopp-Klick einfach weiter.
            if self.cancelled() {
                warn!("Warten auf FLUX-Lauf {} durch Nutzer-Abbruch beendet", lauf.stamp);
                return;
            }
            if lauf.ist_fertig() || self.client.server_erreichenbar().await {
                break;
            }

            if letzte_meldung.elapsed() >= Duration::from_secs(MELDE_ABSTAND_SEKUNDEN) {
                letzte_meldung = Instant::now();
                let text = match lauf.letzte_meldung() {
                    Some(meldung) => format!(
                        "FLUX läuft noch ({} s). Der Umschalter meldet: {}",
                        start.elapsed().as_secs(),
                        meldung
                    ),
                    None => format!(
                        "FLUX läuft noch ({} s).",
                        start.elapsed().as_secs()
                    ),
                };
                self.meldung_warten(&text);
            }

            tokio::time::sleep(Duration::from_secs(TAKT_SEKUNDEN)).await;
        }

        info!(
            "FLUX-Lauf {} fertig ({} s gewartet) — Modell-Anfrage läuft",
            lauf.stamp,
            start.elapsed().as_secs()
        );
        self.meldung_warten(&format!(
            "FLUX ist durchgerechnet ({} s), der Text-Server antwortet wieder.",
            start.elapsed().as_secs()
        ));
    }

    /// Die Wartemeldung für die Denk-Leiste der Oberfläche.
    fn meldung_warten(&self, text: &str) {
        let _ = self.tx.send(BackendMsg::ServerWait {
            id: self.task_id.clone(),
            message: text.to_string(),
        });
    }
}
