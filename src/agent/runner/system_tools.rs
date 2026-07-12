//! System-Werkzeuge: D-Bus-Steuerung, Hintergrund-Befehle, Desktop-Benachrichtigung.

use serde_json::Value;

use super::Runner;
use crate::dbus;
use crate::ipc::BackendMsg;

impl Runner {
    /// Schnittstellen/Methoden eines D-Bus-Objekts anzeigen — read-only.
    pub(super) fn execute_dbus_introspect(&self, args: &Value) -> String {
        // Pflichtfelder "service"/"object_path" sind bereits durch den Validierungs-Funnel geprüft.
        let bus = args["bus"].as_str().unwrap_or("session");
        let service = args["service"].as_str().unwrap_or("").trim();
        let path = args["object_path"].as_str().unwrap_or("").trim();
        match dbus::dbus_introspect(bus, service, path) {
            Ok(text) => text,
            Err(e) => format!("FEHLER: {e}"),
        }
    }

    /// Eine D-Bus-Methode aufrufen — mit Sicherheitssperre (kein Herunterfahren/Logout).
    pub(super) async fn execute_dbus_call(&mut self, args: &Value) -> String {
        let bus = args["bus"].as_str().unwrap_or("session").to_string();
        let service = args["service"].as_str().unwrap_or("").trim().to_string();
        let object_path = args["object_path"].as_str().unwrap_or("").trim().to_string();
        let interface = args["interface"].as_str().unwrap_or("").trim().to_string();
        let method = args["method"].as_str().unwrap_or("").trim().to_string();
        // Pflichtfelder service/object_path/interface/method sind bereits durch den
        // Validierungs-Funnel geprüft.

        // Jedes Element von "args" muss als GVariant-Literal-String ankommen (z.B. "5",
        // "true", "'text'"). Zahlen/Bools sind ein häufiger, harmloser Formatfehler der
        // KI — der gemeinte Wert ist richtig, nur der JSON-Typ nicht; die stringifizierte
        // Form ist selbst schon ein gültiges Literal. Objekte/Arrays/null lassen sich
        // dagegen nicht sinnvoll übersetzen — die wurden früher still verworfen (fehlendes
        // Argument, kryptischer gdbus-Fehler); jetzt gibt's stattdessen eine gezielte
        // Fehlermeldung mit Index, statt den Aufruf mit falscher Argumentzahl scheitern
        // zu lassen.
        let mut call_args: Vec<String> = Vec::new();
        if let Some(arr) = args["args"].as_array() {
            for (i, v) in arr.iter().enumerate() {
                match v {
                    Value::String(s) => call_args.push(s.clone()),
                    Value::Number(_) | Value::Bool(_) => call_args.push(v.to_string()),
                    other => {
                        return format!(
                            "FEHLER: 'args'-Element {i} ist kein gültiges GVariant-Literal \
                            ({other} ist ein Objekt/Array/null). Gib jedes Argument als \
                            String an, z.B. \"5\", \"true\" oder \"'text'\"."
                        );
                    }
                }
            }
        }

        // Sicherheitssperre: kein Herunterfahren / Abmelden über D-Bus (bleibt absolut).
        if dbus::is_forbidden_dbus_target(&service, &interface, &method) {
            return "FEHLER: Dieser D-Bus-Aufruf ist gesperrt (würde die Sitzung beenden oder das System herunterfahren).".to_string();
        }

        // Variante B: Systemsteuerung läuft ohne Nachfrage (nur Status-Hinweis).
        let _ = self.tx.send(BackendMsg::ToolResult {
            id: self.task_id.clone(),
            ok: true,
            tool: String::new(),
            label: None,
            output: format!("⚙️ Systemsteuerung: {interface}.{method}"),
            retry_streak: 0,
        });

        match dbus::dbus_call(&bus, &service, &object_path, &interface, &method, &call_args) {
            Ok(text) => text,
            Err(e) => format!("FEHLER: {e}"),
        }
    }

    pub(super) fn execute_list_background(&self) -> String {
        let tasks = crate::shell::background::background_task_snapshot();
        let running: Vec<_> = tasks.iter()
            .filter(|t| t.status == crate::shell::background::BackgroundTaskStatus::Running)
            .collect();
        if running.is_empty() {
            return "Keine Befehle laufen im Hintergrund.".to_string();
        }
        let mut out = format!("{} Hintergrund-Befehl(e):\n", running.len());
        for t in running {
            out.push_str(&format!("#{} (pid {}): {}\n", t.id, t.pid, t.command));
        }
        out
    }

    pub(super) fn execute_stop_background(&self, args: &Value) -> String {
        // Pflichtfeld "id" ist bereits durch den Validierungs-Funnel geprüft.
        let id = args["id"].as_u64().unwrap_or(0) as usize;
        if crate::shell::background::stop_background_task(id) {
            format!("Hintergrund-Befehl #{id} gestoppt.")
        } else {
            format!("Kein Hintergrund-Befehl mit Nummer #{id} gefunden.")
        }
    }

    /// Desktop-Benachrichtigung via D-Bus.
    pub(super) async fn execute_notify(&self, args: &Value) -> String {
        let title = args["title"].as_str().unwrap_or("Horst");
        let message = args["message"].as_str().unwrap_or("");
        match dbus::notify(title, message, dbus::Urgency::Normal).await {
            Ok(_) => "Benachrichtigung gesendet.".to_string(),
            Err(e) => format!("FEHLER bei Benachrichtigung: {e}"),
        }
    }
}
