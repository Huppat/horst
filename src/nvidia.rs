//! Erkennt beim Start NVIDIA-Karten ohne brauchbaren Treiber.
//!
//! Auf frisch installierten Systemen läuft meist der offene nouveau-Treiber — für
//! lokale KI (CUDA) unbrauchbar, und nvcc fehlt ebenfalls. Horsti prüft das beim
//! Start und bietet dem Nutzer die Installation als normalen Agenten-Task an
//! (läuft dann durch den üblichen Genehmigungs- und sudo-Weg — still im
//! Hintergrund Treiber installieren geht nicht, dafür braucht es das Passwort).

use std::path::Path;
use std::process::Command;

/// Das autarke Einrichtungs-Skript (Treiber + nvcc, ganz ohne KI) — wird wie der
/// AT-SPI-Helfer beim Start ins Datenverzeichnis geschrieben.
const SETUP_SCRIPT: &str = include_str!("horsti_nvidia_setup.sh");

fn setup_script_path() -> std::path::PathBuf {
    crate::config::data_dir().join("horsti_nvidia_setup.sh")
}

/// Schreibt das Setup-Skript bei jedem Start neu (damit Updates ankommen). Best effort.
pub fn ensure_setup_script() {
    let path = setup_script_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&path, SETUP_SCRIPT).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
}

/// Startet das Setup-Skript sichtbar in einem Terminalfenster (sudo fragt dort nach
/// dem Passwort). Komplett ohne KI — übersteht damit auch das OpenRouter-Free-Limit.
pub fn run_setup_in_terminal() -> Result<(), String> {
    ensure_setup_script();
    crate::terminal_launch::run_script_in_terminal(&setup_script_path()).map(|_pid| ())
}

pub struct GpuProblem {
    /// Meldung für den Dialog beim Nutzer.
    pub message: String,
}

/// Prüft die GPU-Situation. `None` = keine NVIDIA-Karte oder alles in Ordnung.
pub fn check() -> Option<GpuProblem> {
    if !has_nvidia_gpu() {
        return None;
    }
    let nouveau_active = Path::new("/sys/module/nouveau").exists();
    let driver_ok = command_works("nvidia-smi", &["-L"]);
    let nvcc_ok = command_works("nvcc", &["--version"])
        || Path::new("/usr/local/cuda/bin/nvcc").is_file();

    if !nouveau_active && driver_ok && nvcc_ok {
        return None;
    }

    let mut problems = Vec::new();
    if nouveau_active {
        problems.push("es läuft der veraltete nouveau-Treiber");
    } else if !driver_ok {
        problems.push("der NVIDIA-Treiber fehlt oder funktioniert nicht");
    }
    if !nvcc_ok {
        problems.push("das CUDA-Toolkit (nvcc) fehlt");
    }
    let problem_text = problems.join(" und ");

    Some(GpuProblem {
        message: format!(
            "In diesem Rechner steckt eine NVIDIA-Grafikkarte, aber {problem_text}. \
            Ohne den richtigen Treiber ist die Karte praktisch unbrauchbar (keine \
            lokale KI, keine Hardware-Beschleunigung). Soll ich das jetzt automatisch \
            beheben? Es öffnet sich ein Fenster, das dein Passwort fragt — ganz ohne \
            KI, verbraucht also kein Kontingent. Am Ende ist ein Neustart nötig."
        ),
    })
}

/// NVIDIA-Karte im System? Direkt über PCI-Vendor-IDs (0x10de), ohne lspci-Abhängigkeit.
fn has_nvidia_gpu() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/bus/pci/devices") else {
        return false;
    };
    for entry in entries.flatten() {
        if let Ok(vendor) = std::fs::read_to_string(entry.path().join("vendor")) {
            if vendor.trim() == "0x10de" {
                return true;
            }
        }
    }
    false
}

/// Läuft das Kommando erfolgreich durch? (fehlend oder Fehlschlag = false)
fn command_works(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
