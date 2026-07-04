/// D-Bus-Integration für Horst.
///
/// Nutzt `org.freedesktop.Notifications` für Desktop-Benachrichtigungen und
/// `org.freedesktop.NetworkManager` für Netzwerk-Events (Verbindung verloren/wieder da).

use anyhow::Result;
use std::collections::HashMap;
use tracing::{info, warn};
use zbus::Connection;

// ── Desktop-Benachrichtigungen ───────────────────────────────────────────────

/// Sendet eine Desktop-Benachrichtigung via D-Bus.
/// Funktioniert auf GNOME, Cinnamon, KDE und allen anderen freedesktop-kompatiblen Desktops.
pub async fn notify(summary: &str, body: &str, urgency: Urgency) -> Result<u32> {
    let conn = Connection::session().await?;
    let proxy = zbus::Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await?;

    let mut hints: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    let urgency_val: u8 = match urgency {
        Urgency::Normal => 1,
        Urgency::Critical => 2,
    };
    hints.insert("urgency", zbus::zvariant::Value::U8(urgency_val));

    let id: u32 = proxy
        .call(
            "Notify",
            &(
                "Horst",         // app_name
                0u32,            // replaces_id (0 = neue Benachrichtigung)
                "dialog-information", // app_icon
                summary,
                body,
                Vec::<&str>::new(), // actions
                hints,
                5000i32,         // timeout in ms (-1 = nie, 0 = Standard, >0 = ms)
            ),
        )
        .await?;

    info!("Benachrichtigung gesendet: {summary}");
    Ok(id)
}

#[derive(Debug, Clone, Copy)]
pub enum Urgency {
    Normal,
    Critical,
}

// ── Netzwerk-Status ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum NetworkState {
    Connected,
    Disconnected,
    Unknown,
}

/// Wartet auf Netzwerk-Statusänderungen und ruft den Callback auf.
/// Läuft dauerhaft — in einem eigenen tokio::spawn aufrufen.
pub async fn watch_network<F>(mut on_change: F)
where
    F: FnMut(NetworkState) + Send + 'static,
{
    let conn = match Connection::system().await {
        Ok(c) => c,
        Err(e) => {
            warn!("D-Bus System-Bus nicht erreichbar, Netzwerk-Watch deaktiviert: {e}");
            return;
        }
    };

    let proxy = match zbus::Proxy::new(
        &conn,
        "org.freedesktop.NetworkManager",
        "/org/freedesktop/NetworkManager",
        "org.freedesktop.NetworkManager",
    )
    .await
    {
        Ok(p) => p,
        Err(e) => {
            warn!("NetworkManager-Proxy nicht erreichbar: {e}");
            return;
        }
    };

    // Polling-Fallback alle 10 Sekunden (statt Signal-Watch für Portabilität)
    let mut last = NetworkState::Unknown;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        if let Ok(state) = proxy.get_property::<u32>("State").await {
            let net_state = match state {
                70 => NetworkState::Connected,
                20 | 10 => NetworkState::Disconnected,
                _ => NetworkState::Unknown,
            };
            if net_state != last {
                last = net_state.clone();
                on_change(net_state);
            }
        }
    }
}

// ── D-Bus-Steuerung (generische Aufrufe) ─────────────────────────────────────
//
// Horst kann darüber das System und moderne Dienste steuern (Lautstärke, Helligkeit,
// Media-Player, Desktop-Einstellungen, Systemdienste ...). Backend ist `gdbus`, weil es
// die D-Bus-Typkonvertierung robust übernimmt. Verändernde Aufrufe brauchen die
// Genehmigung des Nutzers (siehe runner.rs); Introspektion ist read-only.

use std::process::Command;

/// Hart gesperrte D-Bus-Ziele: alles, was die Sitzung beendet oder das System
/// herunterfährt/aussetzt. Das D-Bus-Tool umgeht die Shell-Sperren, daher braucht
/// es eine EIGENE Sperre (Lehre aus dem Cinnamon-Logout-Vorfall).
pub fn is_forbidden_dbus_target(service: &str, interface: &str, method: &str) -> bool {
    let s = service.to_ascii_lowercase();
    let i = interface.to_ascii_lowercase();
    let m = method.to_ascii_lowercase();

    // Eindeutig gefährliche Methoden — egal über welchen Dienst.
    const POWER_METHODS: [&str; 11] = [
        "poweroff", "reboot", "halt", "suspend", "hibernate", "hybridsleep",
        "suspendthenhibernate", "shutdown", "poweroffwithflags", "rebootwithflags",
        "haltwithflags",
    ];
    if POWER_METHODS.iter().any(|p| m == *p || m.starts_with(p)) {
        return true;
    }

    // Session-Manager: Abmelden/Beenden der Sitzung.
    let is_session_service = s.contains("sessionmanager")
        || s.contains("session")
        || i.contains("sessionmanager")
        || s.contains("login1");
    if is_session_service
        && (m.contains("logout") || m.contains("shutdown") || m.contains("reboot")
            || m.contains("terminate") || m.contains("kill") || m.contains("quit")
            || m.contains("exit"))
    {
        return true;
    }

    false
}

/// Der jeweils andere Bus — für den automatischen Fallback bei ServiceUnknown.
fn other_bus(bus: &str) -> &'static str {
    if bus.eq_ignore_ascii_case("system") { "session" } else { "system" }
}

/// "Kein Dienst mit diesem Namen auf DIESEM Bus" — der klassische Falscher-Bus-Fehler
/// (z.B. NetworkManager auf dem Session-Bus gesucht). Nur dann lohnt der Fallback;
/// andere Fehler (falsche Methode, falsche Argumente) wären auf dem anderen Bus gleich.
fn is_service_unknown(err: &str) -> bool {
    err.contains("ServiceUnknown") || err.contains("not provided by any .service")
}

/// Führt einen D-Bus-Methodenaufruf aus. `bus` ist "session" (Standard) oder "system".
/// Kennt der gewählte Bus den Dienst nicht, wird automatisch der andere Bus probiert —
/// das Modell wählt anfangs oft den falschen (Systemdienste wie NetworkManager leben
/// auf dem System-Bus). Der Hinweis im Ergebnis bringt ihm den richtigen Bus bei.
pub fn dbus_call(
    bus: &str,
    service: &str,
    object_path: &str,
    interface: &str,
    method: &str,
    args: &[String],
) -> Result<String> {
    match dbus_call_once(bus, service, object_path, interface, method, args) {
        Err(e) if is_service_unknown(&e.to_string()) => {
            let fallback = other_bus(bus);
            match dbus_call_once(fallback, service, object_path, interface, method, args) {
                Ok(out) => Ok(format!(
                    "{out}\n\n[Hinweis: '{service}' liegt auf dem {fallback}-Bus, nicht auf \
                    '{bus}'. Nutze bei weiteren Aufrufen bus:\"{fallback}\".]"
                )),
                Err(_) => Err(e), // ursprünglichen Fehler melden, nicht den Fallback-Fehler
            }
        }
        other => other,
    }
}

/// Ein einzelner `gdbus call` auf genau einem Bus. `args` sind GVariant-Literale
/// (String: "'text'", Zahl: "5", Boolean: "true").
fn dbus_call_once(
    bus: &str,
    service: &str,
    object_path: &str,
    interface: &str,
    method: &str,
    args: &[String],
) -> Result<String> {
    let bus_flag = if bus.eq_ignore_ascii_case("system") {
        "--system"
    } else {
        "--session"
    };

    let mut cmd = Command::new("gdbus");
    cmd.arg("call")
        .arg(bus_flag)
        .arg("--dest")
        .arg(service)
        .arg("--object-path")
        .arg(object_path)
        .arg("--method")
        .arg(format!("{interface}.{method}"));
    for a in args {
        cmd.arg(a);
    }

    let output = cmd
        .output()
        .map_err(|e| anyhow::anyhow!("gdbus konnte nicht gestartet werden: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if output.status.success() {
        if stdout.is_empty() {
            Ok("Aufruf erfolgreich (keine Rückgabe).".to_string())
        } else {
            Ok(stdout)
        }
    } else {
        Err(anyhow::anyhow!(
            "D-Bus-Aufruf fehlgeschlagen: {}",
            if stderr.is_empty() { "unbekannter Fehler" } else { &stderr }
        ))
    }
}

/// Listet die Schnittstellen/Methoden eines D-Bus-Objekts auf (read-only).
/// Mit demselben automatischen Bus-Fallback wie dbus_call.
pub fn dbus_introspect(bus: &str, service: &str, object_path: &str) -> Result<String> {
    match dbus_introspect_once(bus, service, object_path) {
        Err(e) if is_service_unknown(&e.to_string()) => {
            let fallback = other_bus(bus);
            match dbus_introspect_once(fallback, service, object_path) {
                Ok(out) => Ok(format!(
                    "{out}\n\n[Hinweis: '{service}' liegt auf dem {fallback}-Bus, nicht auf \
                    '{bus}'. Nutze bei weiteren Aufrufen bus:\"{fallback}\".]"
                )),
                Err(_) => Err(e),
            }
        }
        other => other,
    }
}

fn dbus_introspect_once(bus: &str, service: &str, object_path: &str) -> Result<String> {
    let bus_flag = if bus.eq_ignore_ascii_case("system") {
        "--system"
    } else {
        "--session"
    };

    let output = Command::new("gdbus")
        .arg("introspect")
        .arg(bus_flag)
        .arg("--dest")
        .arg(service)
        .arg("--object-path")
        .arg(object_path)
        .arg("--only-properties")
        .output()
        .map_err(|e| anyhow::anyhow!("gdbus konnte nicht gestartet werden: {e}"))?;

    // --only-properties scheitert, wenn es keine gibt; dann volle Introspektion.
    if output.status.success() && !output.stdout.is_empty() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }

    let full = Command::new("gdbus")
        .arg("introspect")
        .arg(bus_flag)
        .arg("--dest")
        .arg(service)
        .arg("--object-path")
        .arg(object_path)
        .output()
        .map_err(|e| anyhow::anyhow!("gdbus konnte nicht gestartet werden: {e}"))?;

    if full.status.success() {
        Ok(String::from_utf8_lossy(&full.stdout).trim().to_string())
    } else {
        Err(anyhow::anyhow!(
            "Introspektion fehlgeschlagen: {}",
            String::from_utf8_lossy(&full.stderr).trim()
        ))
    }
}
