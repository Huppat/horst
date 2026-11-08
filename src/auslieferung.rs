//! Erneuert die Dateien, die Horst ausliefert — der Weg, den der Installer mit
//! `horst --auslieferung` geht, wenn Horst auf diesem Rechner schon installiert ist.
//!
//! Horst selbst schreibt diese Dateien nur an, wenn sie **fehlen** (`ensure_umschalter`,
//! `ensure_default_skills`): eigene Änderungen des Nutzers bleiben so erhalten, aber einem
//! vorhandenen Umschalter und vorhandenen Anleitungen bringt ein Update sonst nichts. Dieser
//! Ast ist der einzige Ort, der ausgelieferte Dateien überschreiben darf — und er tut das
//! nur auf ausdrücklichen Auftrag (Installer-Klickbox „Nur Horst aktualisieren").
//!
//! Jede ersetzte Datei landet vorher in `erneuert-vorher/`, damit eine eigene Änderung nicht
//! verloren ist. Der Maschinenblock des Umschalters bleibt erhalten
//! (`flux_umschalter::umschalter_mit_block`): ohne ihn wäre die Bild-Erzeugung nach einem
//! Update nicht mehr an diesen Rechner gehängt.

use std::path::{Path, PathBuf};

use tracing::info;

/// Ordner, in dem eine ersetzte Datei vorher landet.
fn vorher_ordner() -> PathBuf {
    crate::config::data_dir().join("erneuert-vorher")
}

/// Die alte Fassung sichern, bevor sie ersetzt wird. Der Zeitstempel im Namen hält jede
/// Erneuerung eigen — die Sicherung eines früheren Updates bleibt liegen.
fn sichern(datei: &Path) -> Option<PathBuf> {
    let name = datei.file_name()?.to_string_lossy().to_string();
    let zeit = chrono::Local::now().format("%Y-%m-%d-%H%M%S");
    let ziel = vorher_ordner().join(format!("{name}.{zeit}"));
    std::fs::copy(datei, &ziel).ok()?;
    Some(ziel)
}

/// Erneuert, was Horst ausliefert, und gibt für jede Datei einen Satz zurück, was
/// passiert ist. Eine fehlgeschlagene Datei meldet sich im Text und bricht nichts ab:
/// zwei erneuerte Dateien sind mehr als keine.
pub fn erneuern() -> Vec<String> {
    let _ = std::fs::create_dir_all(vorher_ordner());
    let mut meldungen = Vec::new();

    // Die Vorlage ist kein Nutzerbesitz — sie wird ohnehin bei jedem Horst-Start neu
    // geschrieben und ist nur der Stoff, aus dem die Einrichtungsroutine den Umschalter setzt.
    let vorlage = crate::flux_umschalter::ensure_vorlage();
    meldungen.push(format!("Vorlage erneuert: {}", vorlage.display()));

    meldungen.push(erneuere_umschalter());

    for (name, inhalt) in crate::skills::ausgelieferte_anleitungen() {
        meldungen.push(erneuere_anleitung(&crate::skills::skills_ordner().join(name), inhalt));
    }

    for meldung in &meldungen {
        info!("Auslieferung: {meldung}");
    }
    meldungen
}

/// Der Umschalter: die ausgelieferte Fassung, aber mit dem Maschinenblock dieser Maschine.
fn erneuere_umschalter() -> String {
    let pfad = crate::flux_umschalter::umschalter_path();
    if !pfad.exists() {
        crate::flux_umschalter::ensure_umschalter();
        return if pfad.exists() {
            format!("Umschalter angelegt: {}", pfad.display())
        } else {
            format!("Umschalter konnte nicht angelegt werden: {}", pfad.display())
        };
    }

    let block = crate::flux_umschalter::maschinenblock(&pfad);
    let neu = crate::flux_umschalter::umschalter_mit_block(&block);
    let alt = std::fs::read_to_string(&pfad).unwrap_or_default();
    if alt == neu {
        return format!("Umschalter unverändert (schon aktuell): {}", pfad.display());
    }

    let gesichert = sichern(&pfad);
    crate::flux_umschalter::hingeschrieben(&pfad, &neu, 0o755);
    if !pfad.exists() {
        return format!("Umschalter konnte nicht erneuert werden: {}", pfad.display());
    }
    match gesichert {
        Some(ort) => format!(
            "Umschalter erneuert (Maschinenblock erhalten: {} Zeilen), alte Fassung gesichert nach {}: {}",
            block.len(),
            ort.display(),
            pfad.display()
        ),
        None => format!(
            "Umschalter erneuert, aber die alte Fassung ließ sich nicht sichern: {}",
            pfad.display()
        ),
    }
}

/// Eine ausgelieferte Anleitung: angelegt, wo sie fehlt, erneuert wo sie anders ist,
/// unberührt wo sie schon dem Stand dieses Programms entspricht.
fn erneuere_anleitung(pfad: &Path, inhalt: &str) -> String {
    if !pfad.exists() {
        if let Some(elter) = pfad.parent() {
            let _ = std::fs::create_dir_all(elter);
        }
        return match std::fs::write(pfad, inhalt) {
            Ok(()) => format!("Anleitung angelegt: {}", pfad.display()),
            Err(e) => format!("Anleitung konnte nicht angelegt werden ({}): {}", pfad.display(), e),
        };
    }

    let alt = std::fs::read_to_string(pfad).unwrap_or_default();
    if alt == inhalt {
        return format!("Anleitung unverändert (schon aktuell): {}", pfad.display());
    }

    let gesichert = sichern(pfad);
    match std::fs::write(pfad, inhalt) {
        Ok(()) => match gesichert {
            Some(ort) => format!(
                "Anleitung erneuert, alte Fassung gesichert nach {}: {}",
                ort.display(),
                pfad.display()
            ),
            None => format!("Anleitung erneuert, Sicherung misslungen: {}", pfad.display()),
        },
        Err(e) => format!("Anleitung konnte nicht erneuert werden ({}): {}", pfad.display(), e),
    }
}
