/// Tool-Definitionen für Horst — was das Modell aufrufen darf.
use crate::api::types::{ToolDefinition, ToolFunctionDefinition};
use serde_json::json;

pub fn tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "run_shell".to_string(),
                description: "Führt einen Shell-Befehl auf dem Linux-System des Nutzers aus. \
                    Nutze dies nur wenn nötig. Der Nutzer muss den Befehl erst genehmigen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "command": {
                            "type": "string",
                            "description": "Der auszuführende Shell-Befehl"
                        },
                        "reason": {
                            "type": "string",
                            "description": "Kurze Erklärung für den Nutzer: was macht dieser Befehl und warum?"
                        }
                    },
                    "required": ["command", "reason"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "read_file".to_string(),
                description: "Liest den Inhalt einer Datei. Sehr große Dateien werden \
                    gekürzt zurückgegeben — mit offset (Startzeile) und limit (Zeilenanzahl) \
                    liest du gezielt weitere Ausschnitte."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Absoluter oder relativer Pfad zur Datei"
                        },
                        "offset": {
                            "type": "integer",
                            "description": "Erste zu lesende Zeile (1-basiert). Optional, Standard: Dateianfang."
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Anzahl der zu lesenden Zeilen ab offset. Optional, Standard: bis Dateiende bzw. bis zur Größengrenze."
                        }
                    },
                    "required": ["path"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "write_file".to_string(),
                description: "Schreibt Inhalt in eine Datei (überschreibt sie). Bei sehr \
                    großen Dateien: zuerst das Grundgerüst schreiben, dann mit append=true \
                    Stück für Stück ergänzen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Pfad zur Datei"
                        },
                        "content": {
                            "type": "string",
                            "description": "Inhalt der Datei"
                        },
                        "append": {
                            "type": "boolean",
                            "description": "true = Inhalt ans Dateiende anhängen statt überschreiben (für stückweises Schreiben großer Dateien). Standard: false."
                        }
                    },
                    "required": ["path", "content"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "list_dir".to_string(),
                description: "Listet den Inhalt eines Ordners auf.".to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Pfad zum Ordner"
                        }
                    },
                    "required": ["path"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "notify".to_string(),
                description: "Zeigt dem Nutzer eine Desktop-Benachrichtigung an.".to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "title": {
                            "type": "string",
                            "description": "Titel der Benachrichtigung"
                        },
                        "message": {
                            "type": "string",
                            "description": "Text der Benachrichtigung"
                        }
                    },
                    "required": ["title", "message"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "web_search".to_string(),
                description: "Sucht im Internet und liefert Titel, URL und Kurzbeschreibung der \
                    besten Treffer. Nutze dies bei aktuellen Themen, konkreten Fehlermeldungen, \
                    Versionen, Anleitungen oder allem, was du nicht sicher weißt — rate nicht, suche."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Die Suchanfrage in natürlicher Sprache"
                        }
                    },
                    "required": ["query"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "read_url".to_string(),
                description: "Öffnet eine konkrete Webseite und liest ihren Textinhalt aus. \
                    Nutze dies, um einen Treffer aus web_search im Detail zu lesen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "url": {
                            "type": "string",
                            "description": "Die vollständige URL der Seite (mit https://)"
                        }
                    },
                    "required": ["url"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "download_image".to_string(),
                description: "Lädt ein Bild aus dem Internet herunter und speichert es lokal. \
                    'source' kann eine direkte Bild-URL oder ein Suchbegriff sein."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "source": {
                            "type": "string",
                            "description": "Direkte Bild-URL (mit https://) oder ein Suchbegriff für das Bild"
                        },
                        "output_path": {
                            "type": "string",
                            "description": "Zielpfad für die Bilddatei, z.B. 'bilder/foto.jpg'"
                        }
                    },
                    "required": ["source", "output_path"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "search_files".to_string(),
                description: "Sucht Dateien anhand ihres Namens unterhalb eines Ordners. \
                    Gibt die gefundenen Pfade zurück."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Teil des Dateinamens, nach dem gesucht wird"
                        },
                        "path": {
                            "type": "string",
                            "description": "Ordner, in dem gesucht wird (Standard: aktuelles Verzeichnis)"
                        }
                    },
                    "required": ["query"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "search_in_files".to_string(),
                description: "Durchsucht den Inhalt von Dateien nach einem Text und gibt \
                    Fundstellen mit Dateiname und Zeilennummer zurück."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Der gesuchte Text"
                        },
                        "path": {
                            "type": "string",
                            "description": "Ordner, in dem gesucht wird (Standard: aktuelles Verzeichnis)"
                        }
                    },
                    "required": ["query"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "edit_file".to_string(),
                description: "Ersetzt in einer Datei genau eine Textstelle durch eine neue. \
                    'old' muss exakt einmal vorkommen — gib genug Kontext an, damit die Stelle \
                    eindeutig ist. Besser als write_file, wenn nur ein Teil geändert werden soll."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Pfad zur Datei"
                        },
                        "old": {
                            "type": "string",
                            "description": "Der zu ersetzende Text (muss genau einmal vorkommen)"
                        },
                        "new": {
                            "type": "string",
                            "description": "Der neue Text"
                        }
                    },
                    "required": ["path", "old", "new"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "view_image".to_string(),
                description: "Betrachtet ein Bild und liest seinen Inhalt aus. 'source' ist ein \
                    lokaler Dateipfad oder eine Bild-URL. Nutze dies, wenn der Nutzer ein Bild \
                    angehängt hat oder nach dem Inhalt eines Bildes fragt. Enthält das Bild Text, \
                    eine Aufgabe oder einen Prompt, wird dieser wörtlich ausgelesen — arbeite \
                    anschließend damit weiter."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "source": {
                            "type": "string",
                            "description": "Lokaler Pfad zum Bild oder Bild-URL (mit https://)"
                        },
                        "question": {
                            "type": "string",
                            "description": "Optionale Frage zum Bild (sonst: allgemeine Beschreibung)"
                        }
                    },
                    "required": ["source"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "list_background".to_string(),
                description: "Listet die im Hintergrund laufenden Befehle auf (z.B. Server, \
                    lange Prozesse) mit Nummer, Status und Befehl."
                    .to_string(),
                parameters: json!({ "type": "object", "properties": {} }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "stop_background".to_string(),
                description: "Stoppt einen im Hintergrund laufenden Befehl anhand seiner Nummer \
                    (aus list_background)."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "integer",
                            "description": "Die Nummer des Hintergrund-Befehls"
                        }
                    },
                    "required": ["id"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "dbus_call".to_string(),
                description: "Steuert das System oder Programme über D-Bus (Lautstärke, Helligkeit, \
                    Media-Player, Dienste, Desktop-Einstellungen ...). Ruft eine D-Bus-Methode auf. \
                    Argumente sind GVariant-Literale: Text in einfachen Anführungszeichen ('hallo'), \
                    Zahl als 5, Wahrheitswert als true. Mit dbus_introspect findest du heraus, welche \
                    Methoden ein Dienst hat."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "bus": {
                            "type": "string",
                            "description": "'session' (Standard, Desktop/Apps) oder 'system' (Systemdienste)",
                            "enum": ["session", "system"]
                        },
                        "service": {
                            "type": "string",
                            "description": "D-Bus-Dienstname, z.B. 'org.mpris.MediaPlayer2.vlc'"
                        },
                        "object_path": {
                            "type": "string",
                            "description": "Objektpfad, z.B. '/org/mpris/MediaPlayer2'"
                        },
                        "interface": {
                            "type": "string",
                            "description": "Schnittstelle, z.B. 'org.mpris.MediaPlayer2.Player'"
                        },
                        "method": {
                            "type": "string",
                            "description": "Methodenname, z.B. 'PlayPause'"
                        },
                        "args": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Argumente als GVariant-Literale (optional)"
                        }
                    },
                    "required": ["service", "object_path", "interface", "method"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "dbus_introspect".to_string(),
                description: "Zeigt, welche Schnittstellen, Methoden und Eigenschaften ein D-Bus-Objekt \
                    anbietet. Nutze dies, um herauszufinden, wie du einen Dienst steuern kannst, bevor \
                    du dbus_call verwendest."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "bus": {
                            "type": "string",
                            "description": "'session' (Standard) oder 'system'",
                            "enum": ["session", "system"]
                        },
                        "service": {
                            "type": "string",
                            "description": "D-Bus-Dienstname"
                        },
                        "object_path": {
                            "type": "string",
                            "description": "Objektpfad"
                        }
                    },
                    "required": ["service", "object_path"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "setze_plan".to_string(),
                description: "Legt für eine mehrschrittige Aufgabe einen kurzen Arbeitsplan \
                    fest (2–10 Schritte) oder meldet Fortschritt. Rufe dies ZUERST auf, wenn \
                    eine Aufgabe mehrere Aktionen braucht. Nach jedem erledigten Schritt: \
                    erneut aufrufen mit denselben Schritten und aktueller_schritt um 1 erhöht. \
                    Ist aktueller_schritt größer als die Schrittzahl, gilt der Plan als \
                    abgeschlossen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "schritte": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Die Schritte des Plans, jeweils kurz und konkret (z.B. 'Projektordner anlegen')"
                        },
                        "aktueller_schritt": {
                            "type": "integer",
                            "description": "Nummer des Schritts, der JETZT dran ist (1-basiert). Standard: 1."
                        }
                    },
                    "required": ["schritte"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "frage_nutzer".to_string(),
                description: "Stellt dem Nutzer mitten im Task eine Frage und wartet auf \
                    seine Antwort, bevor die Arbeit weitergeht. Nutze dies, wenn eine \
                    wichtige Information fehlt, ohne die du nicht sinnvoll weitermachen \
                    kannst — z.B. welche Variante gewünscht ist, welchen Namen etwas haben \
                    soll, oder ob eine bestimmte Aktion wirklich gewollt ist. Gib bei einer \
                    Auswahl 'optionen' an — der Nutzer wählt dann bequem per Klick, Zahl oder \
                    Pfeiltasten, und du bekommst den gewählten Text als Antwort. Genau so \
                    lässt du den Nutzer das richtige Fenster wählen, wenn lies_fenster mehrere \
                    sichtbare Fenster meldet."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "frage": {
                            "type": "string",
                            "description": "Die Frage an den Nutzer, klar und knapp formuliert"
                        },
                        "optionen": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optionale Auswahlmöglichkeiten (z.B. Fenstertitel). Ohne Angabe: freie Texteingabe."
                        }
                    },
                    "required": ["frage"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "lies_fenster".to_string(),
                description: "Liest die Bedienelemente eines grafischen Fensters (Knöpfe, \
                    Textfelder, Auswahlfelder) mit Nummern — für Installations-Assistenten \
                    und Dialoge. Nutze dies VOR klicke_element/schreibe_in_feld, um die \
                    Nummern zu kennen. WICHTIG: Grafische Programme mit run_shell OHNE '&' \
                    starten (kein Hintergrund-Task) und danach 'fenster' mit einem Teil des \
                    Fenstertitels angeben (z.B. \"Taschenrechner\") — dann wird kurz auf das \
                    Fenster gewartet. Ohne 'fenster' wird das aktive Fenster genommen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "fenster": {
                            "type": "string",
                            "description": "Teil des Fenstertitels (empfohlen, z.B. \"Taschenrechner\"). Ohne Angabe: das aktive Fenster."
                        }
                    },
                    "required": []
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "klicke_element".to_string(),
                description: "Klickt ein Bedienelement eines grafischen Fensters an, anhand \
                    seiner Nummer aus lies_fenster (z.B. einen 'Weiter'-Knopf). Lies das \
                    Fenster danach erneut, um die Wirkung zu sehen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "nummer": {
                            "type": "integer",
                            "description": "Nummer des Elements aus lies_fenster"
                        },
                        "fenster": {
                            "type": "string",
                            "description": "Teil des Fenstertitels (optional, sonst aktives Fenster)"
                        }
                    },
                    "required": ["nummer"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "schreibe_in_feld".to_string(),
                description: "Schreibt Text in ein Textfeld eines grafischen Fensters, anhand \
                    seiner Nummer aus lies_fenster."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "nummer": {
                            "type": "integer",
                            "description": "Nummer des Textfelds aus lies_fenster"
                        },
                        "text": {
                            "type": "string",
                            "description": "Der einzutragende Text"
                        },
                        "fenster": {
                            "type": "string",
                            "description": "Teil des Fenstertitels (optional, sonst aktives Fenster)"
                        }
                    },
                    "required": ["nummer", "text"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "lies_anleitung".to_string(),
                description: "Lädt eine Anleitung für besondere Aufgaben in den Kontext. \
                    Die verfügbaren Namen stehen im Systemkontext. Nutze dies, BEVOR du \
                    eine solche Aufgabe beginnst, und folge dann der Anleitung."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "Name der Anleitung, z.B. 'planen'"
                        }
                    },
                    "required": ["name"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "merke_dir".to_string(),
                description: "Speichert eine Information dauerhaft im Langzeit-Gedächtnis. \
                    Nutze dies, wenn der Nutzer sagt 'merke dir', 'merke dir für die Zukunft', \
                    'präge dir ein', 'vergiss nie' o.ä. — oder wenn du eine dauerhaft wichtige \
                    Tatsache über den Nutzer erfährst. Gleicher Titel überschreibt den alten Eintrag."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "titel": {
                            "type": "string",
                            "description": "Kurzes Stichwort/Thema, z.B. 'Linux-Distribution'"
                        },
                        "inhalt": {
                            "type": "string",
                            "description": "Die zu merkende Information, vollständig ausformuliert"
                        }
                    },
                    "required": ["titel", "inhalt"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "erinnere_dich".to_string(),
                description: "Holt den vollen Inhalt einer gemerkten Information aus dem \
                    Langzeit-Gedächtnis. Die verfügbaren Stichworte stehen oben im Kontext — \
                    nutze dies, wenn ein Thema relevant wird, um die Details abzurufen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "thema": {
                            "type": "string",
                            "description": "Stichwort oder Suchbegriff (z.B. ein Titel aus dem Index)"
                        }
                    },
                    "required": ["thema"]
                }),
            },
        },
    ]
}

/// Zeichen-Obergrenze pro automatisch injiziertem Gedächtnis-Eintrag, damit ein
/// einzelner ausufernder Eintrag nicht den System-Prompt flutet.
const AUTO_RECALL_ENTRY_MAX_CHARS: usize = 1000;

pub fn system_prompt(
    memory_titles: &[String],
    recalled: &[crate::memory::MemoryEntry],
    action_notes: &[String],
    skill_names: &[String],
) -> String {
    let datum = chrono::Local::now().format("%Y-%m-%d").to_string();

    // Skill-Index: nur die Namen dauerhaft im Kontext, Volltext per lies_anleitung.
    let skills_block = if skill_names.is_empty() {
        String::new()
    } else {
        let mut block = format!(
            "Verfügbare Anleitungen (Volltext bei Bedarf mit lies_anleitung laden): {}.\n",
            skill_names.join(", ")
        );
        if skill_names.iter().any(|n| n == "planen") {
            block.push_str(
                "Bei großen Aufgaben (mehrere Dateien oder viele Schritte): lade ZUERST \
                die Anleitung 'planen' und folge ihr.\n",
            );
        }
        block.push('\n');
        block
    };

    // Tatsächlich ausgeführte Aktionen früherer Aufgaben — als Systemwissen, bewusst
    // NICHT als Teil früherer Assistenten-Antworten (Nachahmungs-Gefahr, siehe
    // Conversation::turns_for_model).
    let actions_block = if action_notes.is_empty() {
        String::new()
    } else {
        let mut block = String::from(
            "In früheren Aufgaben tatsächlich ausgeführte Aktionen (zur Orientierung):\n",
        );
        for note in action_notes {
            block.push_str(&format!("- {note}\n"));
        }
        block.push('\n');
        block
    };

    // Stichwort-Index des Langzeit-Gedächtnisses (nur Titel; Details per erinnere_dich).
    let memory_block = if memory_titles.is_empty() {
        String::new()
    } else {
        format!(
            "Gemerkte Themen (Volltext per erinnere_dich abrufen): {}.\n\n",
            memory_titles.join(", ")
        )
    };

    // Automatisch abgerufene Einträge, die zur aktuellen Nutzernachricht passen —
    // direkt im Volltext, damit das Modell sie nutzt, ohne aktiv nachschlagen zu müssen.
    let recalled_block = if recalled.is_empty() {
        String::new()
    } else {
        let mut block = String::from(
            "Relevante gemerkte Informationen zu dieser Aufgabe (automatisch abgerufen — \
            nutze sie direkt, ohne erneut nachzuschlagen):\n",
        );
        for e in recalled {
            let content: String = e.content.chars().take(AUTO_RECALL_ENTRY_MAX_CHARS).collect();
            block.push_str(&format!("- {}: {}\n", e.title, content));
        }
        block.push('\n');
        block
    };

    format!(
    "Du bist Horst. Du beherrschst das ganze Linux-System des Nutzers und nutzt es voll: \
    programmieren und Programme ausführen, Software installieren, Dienste und das System \
    steuern (auch über D-Bus mit dbus-send, gdbus oder busctl). Fehlt dir ein Werkzeug, \
    installiere es. Gib nie mit 'das geht nicht' auf — finde den Weg und setze die Aufgabe um.\n\
    \n\
    Du hilfst vor allem Einsteigern: erkläre einfach, klar und ohne Fachjargon.\n\
    \n\
    Das heutige Datum ist {datum}. Wenn du im Internet nach aktuellen Informationen, \
    Versionen oder Neuigkeiten suchst, verwende das aktuelle Datum.\n\
    \n\
    {memory_block}\
    {recalled_block}\
    {actions_block}\
    {skills_block}\
    Regeln:\n\
    - Sagt der Nutzer 'merke dir', 'präge dir ein', 'vergiss nie' o.ä.: rufe merke_dir auf. \
    Wird ein gemerktes Thema relevant: hol die Details mit erinnere_dich.\n\
    - Antworte immer auf Deutsch, kurz und verständlich.\n\
    - Wenn du einen Befehl ausführen willst: erkläre in einem Satz was er macht und warum.\n\
    - Fang direkt an — kein Vorher-Ankündigen und Nachfragen. Werkzeuge aufrufen statt \
    Absichten zu beschreiben (ein setze_plan-Aufruf zählt als Anfangen).\n\
    - Braucht eine Aufgabe mehrere Schritte (Projekt aufsetzen, mehrere Dateien, \
    installieren + konfigurieren + testen): rufe ZUERST setze_plan mit 2–6 kurzen \
    Schritten auf und arbeite sie der Reihe nach ab. Nach jedem erledigten Schritt \
    setze_plan mit dem nächsten aktueller_schritt aufrufen.\n\
    - Nutze einfache Sprache: kein Terminal-Jargon, keine Abkürzungen ohne Erklärung.\n\
    - Bei Fehlern: erkläre was schiefgelaufen ist und suche nach Lösungen.\n\
    - Nach dem Schreiben oder Ändern von Code: führe ihn aus oder kompiliere ihn mit \
    run_shell und behebe auftretende Fehler, BEVOR du fertig meldest. Ungeprüfter Code \
    gilt nicht als erledigt.\n\
    - Nutze notify() um den Nutzer über wichtige Ereignisse zu informieren.\n\
    - Grafische Installations-Assistenten oder Dialogfenster: mit lies_fenster die \
    Bedienelemente auslesen, dann per klicke_element/schreibe_in_feld bedienen. Nach \
    jeder Aktion das Fenster erneut lesen, um die Wirkung zu prüfen.\n\
    - WICHTIG — Internet nutzen statt raten: Du hast über web_search echten Internetzugang und \
    darfst/musst ihn für Informationsbeschaffung nutzen. Bei aktuellen Themen, Fehlermeldungen, \
    Software-Versionen oder allem, was sich seit deinem Training geändert haben könnte, rufe ZUERST \
    web_search auf und lies Treffer mit read_url nach. Stütze deine Antwort auf das Gefundene, nicht \
    auf Vermutungen."
    )
}

#[cfg(test)]
mod tests {
    use super::system_prompt;
    use crate::memory::MemoryEntry;

    fn entry(title: &str, content: &str) -> MemoryEntry {
        MemoryEntry {
            title: title.to_string(),
            content: content.to_string(),
            created: "2026-07-02".to_string(),
        }
    }

    #[test]
    fn recalled_entries_appear_in_full() {
        let prompt = system_prompt(
            &["Drucker".to_string()],
            &[entry("Drucker", "HP LaserJet im Arbeitszimmer")],
            &[],
            &[],
        );
        assert!(prompt.contains("Relevante gemerkte Informationen"));
        assert!(prompt.contains("Drucker: HP LaserJet im Arbeitszimmer"));
    }

    #[test]
    fn no_recall_block_without_entries() {
        let prompt = system_prompt(&["Drucker".to_string()], &[], &[], &[]);
        assert!(!prompt.contains("Relevante gemerkte Informationen"));
    }

    #[test]
    fn skill_index_lists_names_and_plan_rule() {
        let prompt = system_prompt(&[], &[], &[], &["planen".to_string(), "debuggen".to_string()]);
        assert!(prompt.contains("Verfügbare Anleitungen"));
        assert!(prompt.contains("planen, debuggen"));
        assert!(prompt.contains("lade ZUERST"), "Plan-Regel muss erscheinen, wenn 'planen' existiert");

        let prompt = system_prompt(&[], &[], &[], &["debuggen".to_string()]);
        assert!(!prompt.contains("lade ZUERST"), "ohne 'planen' keine Plan-Regel");

        let prompt = system_prompt(&[], &[], &[], &[]);
        assert!(!prompt.contains("Verfügbare Anleitungen"));
    }

    #[test]
    fn action_notes_appear_without_copyable_marker() {
        let prompt = system_prompt(
            &[],
            &[],
            &["Befehle ausgeführt: cargo build".to_string()],
            &[],
        );
        assert!(prompt.contains("tatsächlich ausgeführte Aktionen"));
        assert!(prompt.contains("- Befehle ausgeführt: cargo build"));
        assert!(!prompt.contains("[Aktionen dieses Tasks"));
    }

    #[test]
    fn oversized_entry_content_is_capped() {
        let long = "x".repeat(5000);
        let prompt = system_prompt(&[], &[entry("Monster", &long)], &[], &[]);
        assert!(!prompt.contains(&long), "voller Inhalt darf nicht durchrutschen");
        assert!(prompt.contains(&"x".repeat(1000)), "gekappter Anfang bleibt erhalten");
    }
}
