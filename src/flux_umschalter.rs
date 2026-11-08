//! Stellt den FLUX-Umschalter bereit.
//!
//! Der Umschalter ist ein Shell-Skript: es hält den lokalen Modellserver an, rechnet FLUX
//! Bilder selbst (`sd-cli`) und startet den Server danach in jedem Fall wieder — weil sich
//! die beiden Modelle RAM und VRAM nicht teilen.
//!
//! Ausgeliefert wird die **Vorlage**: Sie enthält einen Maschinenblock (Engine, Pfade,
//! Startbefehl), der für sich genommen leer ist. Die Einrichtungsroutine füllt ihn auf die
//! Pfade, die sie gerade eingerichtet hat, und schreibt das Ergebnis als
//! `flux-umschalter.sh`. Eine private FLUX-Startdatei des Nutzers gehört nicht zum Programm
//! — auf einem frisch eingerichteten Rechner gibt es sie gar nicht, darum rechnet der
//! Umschalter FLUX selbst.
//!
//! Der Inhalt lebt in `flux_umschalter.sh` neben diesem Modul. Hier wird nur eingebettet und
//! beim Start hingeschrieben — genauso wie beim AT-SPI-Helfer (`gui`) und dem NVIDIA-Setup
//! (`nvidia`). Das Ausführbar-Bit ist kein Detail: ohne es meldet der Aufruf "keine
//! Berechtigung".

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// Der Umschalter (Strata stoppen → FLUX rechnen → Strata starten).
const UMSCHALTER_SCRIPT: &str = include_str!("flux_umschalter.sh");

pub fn umschalter_path() -> PathBuf {
    crate::config::data_dir().join("flux-umschalter.sh")
}

/// Die Vorlage mit dem leeren Maschinenblock. Die Einrichtungsroutine liest sie und
/// schreibt daraus den gefüllten Umschalter (`umschalter_schreiben()` in
/// `horsti_einrichtung.sh`).
pub fn vorlage_path() -> PathBuf {
    crate::config::data_dir().join("flux-umschalter-vorlage.sh")
}

/// Schreibt eine ausgelieferte Datei und setzt ihr Modus-Bit mit. `auslieferung` benutzt
/// dasselbe Schreiben: ein Skript ohne Ausführbar-Bit meldet beim Aufruf "keine Berechtigung".
pub(crate) fn hingeschrieben(path: &PathBuf, inhalt: &str, modus: u32) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(path, inhalt).is_ok() {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(modus));
    }
}

/// Die Vorlage wird bei jedem Start neu geschrieben, damit Updates ankommen. Sie ist kein
/// Nutzerbesitz — benutzt wird sie nur von der Einrichtungsroutine.
pub fn ensure_vorlage() -> PathBuf {
    let path = vorlage_path();
    hingeschrieben(&path, UMSCHALTER_SCRIPT, 0o644);
    path
}

/// Der fertige Umschalter wird **nur geschrieben, wenn die Datei fehlt**: der Installer
/// hat ihn aus dem eingerichtet, was er selbst gebaut hat, und eigene Änderungen des
/// Nutzers bleiben stehen. Fehlt er und die Einrichtung ist nie gelaufen, kommt die
/// Vorlage mit leerem Maschinenblock — der Umschalter meldet dann, dass die Bild-Erzeugung
/// auf diesem Rechner nicht eingerichtet ist, statt ins Leere zu rechnen.
/// Best effort — ein fehlgeschriebenes Skript darf Horst nicht beim Start aufhalten.
pub fn ensure_umschalter() {
    ensure_vorlage();
    let path = umschalter_path();
    if path.exists() {
        return;
    }
    hingeschrieben(&path, UMSCHALTER_SCRIPT, 0o755);
}

/// Die `MASCHINE_`-Zeilen eines vorhandenen Umschalters — genau die Zeilen, die die
/// Einrichtungsroutine auf dieser Maschine gefüllt hat (Engine, Pfade, Startbefehl,
/// Schritte). Ein leerer Maschinenblock zählt nicht als Block: dann kommt nichts zurück.
pub fn maschinenblock(path: &std::path::Path) -> Vec<String> {
    let inhalt = std::fs::read_to_string(path).unwrap_or_default();
    inhalt
        .lines()
        .filter(|zeile| zeile.starts_with("MASCHINE_") && zeile.contains('='))
        .map(|zeile| zeile.to_string())
        .collect()
}

/// Der ausgelieferte Umschalter mit dem Maschinenblock einer vorhandenen Datei: jede
/// `MASCHINE_`-Zeile des neuen Textes wird durch die gefüllte Zeile derselben Feldes
/// ersetzt, alles andere kommt neu. Das ist dasselbe Verfahren, das `umschalter_schreiben()`
/// in der Einrichtungsroutine per awk macht — ohne es wäre ein eingerichtetes Skript nach
/// einer Erneuerung wieder leer und die Bild-Erzeugung wüsste nichts mehr mit diesem Rechner
/// anzufangen.
pub fn umschalter_mit_block(block: &[String]) -> String {
    UMSCHALTER_SCRIPT
        .lines()
        .map(|zeile| {
            if zeile.starts_with("MASCHINE_") {
                let feld = zeile.split('=').next().unwrap_or(zeile);
                if let Some(gefüllt) = block.iter().find(|z| z.split('=').next() == Some(feld)) {
                    return gefüllt.clone();
                }
            }
            zeile.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}
