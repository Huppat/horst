/// Tool-Definitionen für Horst — was das Modell aufrufen darf.
use crate::api::types::{ToolDefinition, ToolFunctionDefinition};
use serde_json::json;

pub fn tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "run_shell".to_string(),
                description: "Führt einen Shell-Befehl aus. Wichtige Befehle muss der Nutzer \
                    erst genehmigen. Bei Browsern: NIE zwei Instanzen parallel — vor jedem Start \
                    prüfen, ob eine laufende noch gebraucht wird, sie sonst schließen und erst \
                    dann eine neue starten. Browser immer mit Grafikkarte, nie mit \
                    Software-Renderer (kein `--use-angle=swiftshader`, kein `--disable-gpu` bei \
                    Grafikseiten): eine so gerenderte Grafikseite frisst Gigabytes und bremst den \
                    ganzen Rechner aus."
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
                            "description": "Ein Satz für den Nutzer: was macht der Befehl?"
                        },
                        "erwartete_dauer_sekunden": {
                            "type": "integer",
                            "description": "Nur bei absehbar langen Befehlen setzen (Kompilieren, große \
                                Downloads). Standard: 60 Sekunden, danach Abbruch. Obergrenze: 1200 Sekunden."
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
                description: "Liest eine Datei. Große Dateien kommen gekürzt — weitere Teile \
                    mit offset (Startzeile) und limit (Zeilenanzahl) lesen."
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
                description: "Schreibt eine Datei (überschreibt sie). Große Dateien stückweise \
                    mit append=true."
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
                            "description": "true = ans Dateiende anhängen statt überschreiben. Standard: false."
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
                description: "Zeigt dem Nutzer eine Desktop-Benachrichtigung (z.B. wenn eine \
                    lange Hintergrund-Aktion fertig ist)."
                    .to_string(),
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
                description: "Sucht im Internet, liefert Titel, URL und Kurzbeschreibung."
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
                description: "Liest den Textinhalt einer Webseite (z.B. einen Treffer aus \
                    web_search)."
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
                name: "click_link".to_string(),
                description: "Klickt einen Link/Button auf der zuletzt geöffneten Seite und \
                    liest die neue Seite. Es muss vorher eine Seite offen sein (web_search \
                    oder read_url)."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "target": {
                            "type": "string",
                            "description": "Der sichtbare Linktext (oder Teil davon) oder ein CSS-Selektor des Elements, auf das geklickt werden soll"
                        }
                    },
                    "required": ["target"]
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
                description: "Sucht Dateien nach Namen unterhalb eines Ordners, gibt die \
                    Pfade zurück, unabhängig von Groß-/Kleinschreibung. Dafür immer \
                    dieses Werkzeug statt 'find' in run_shell nutzen."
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
                    Fundstellen mit Dateiname und Zeilennummer zurück, unabhängig von \
                    Groß-/Kleinschreibung. Dafür immer dieses Werkzeug statt 'grep' in \
                    run_shell nutzen."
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
                description: "Ersetzt in einer Datei genau eine Textstelle. 'old' muss exakt \
                    einmal vorkommen — genug Kontext angeben. Für Teiländerungen besser als \
                    write_file."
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
                description: "Liest den Inhalt eines Bildes (Dateipfad oder URL). Enthält es \
                    Text oder eine Aufgabe, wird sie wörtlich ausgelesen — damit weiterarbeiten."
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
                description: "Ruft eine D-Bus-Methode auf (Lautstärke, Media-Player, Dienste, \
                    Desktop-Einstellungen ...). Argumente als GVariant-Literale: 'text', 5, true. \
                    Methoden vorher mit dbus_introspect ermitteln."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "bus": {
                            "type": "string",
                            "description": "'session' (Standard: Desktop-Apps, Medienplayer) oder 'system' (Systemdienste: NetworkManager, login1, UPower, systemd1, bluez)",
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
                description: "Zeigt Schnittstellen, Methoden und Eigenschaften eines \
                    D-Bus-Objekts. Vor dbus_call nutzen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "bus": {
                            "type": "string",
                            "description": "'session' (Standard: Desktop-Apps) oder 'system' (Systemdienste: NetworkManager, login1, UPower, systemd1, bluez)",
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
                description: "Arbeitsplan für mehrschrittige Aufgaben (2–10 Schritte). Bei \
                    solchen Aufgaben ZUERST aufrufen. Nach jedem erledigten Schritt erneut \
                    aufrufen: gleiche Schritte, aktueller_schritt um 1 erhöht. \
                    aktueller_schritt über der Schrittzahl = Plan abgeschlossen."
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
                            "description": "Nummer des Schritts, der JETZT dran ist (1-basiert). \
                                Ist alles erledigt: Anzahl der Schritte + 1."
                        }
                    },
                    "required": ["schritte", "aktueller_schritt"]
                }),
            },
        },
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "frage_nutzer".to_string(),
                description: "Stellt dem Nutzer eine Frage und wartet auf die Antwort. Nutzen, \
                    wenn eine wichtige Information fehlt. Bei einer Auswahl 'optionen' angeben \
                    (z.B. Fenstertitel aus lies_fenster). Rückfragen IMMER hierüber stellen, \
                    NIE als normalen Antworttext."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "frage": {
                            "type": "string",
                            "description": "Die Frage an den Nutzer, kurz und klar"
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
                description: "Liest die Bedienelemente eines Fensters (Knöpfe, Textfelder) mit \
                    Nummern — VOR klicke_element/schreibe_in_feld aufrufen. Grafische Programme \
                    mit run_shell und '&' im Hintergrund starten, sonst wartet der Aufruf bis \
                    zum Abbruch. Dann 'fenster' mit einem Teil des Fenstertitels angeben; \
                    ohne 'fenster': das aktive Fenster."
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
                description: "Klickt das Element mit der Nummer aus lies_fenster. Danach das \
                    Fenster neu lesen, um die Wirkung zu sehen."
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
                description: "Schreibt Text in das Textfeld mit der Nummer aus lies_fenster."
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
                description: "Lädt eine Anleitung in den Kontext. Verfügbare Namen stehen im \
                    Systemkontext. VOR der Aufgabe laden und befolgen."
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
                description: "Speichert eine grundlegend dauerhafte Information im \
                    Langzeit-Gedächtnis DIESES RECHNERS. Hierher gehört nur, was ALLE Projekte \
                    etwas angeht: der Nutzer selbst (Name, Gewohnheiten), sein Rechner und seine \
                    Ausstattung, Laufwerke und Partitionen, und dauerhafte Arbeitsregeln \
                    ('immer …', 'nie …'). NIEMALS hierher: Pfade, Dateien, der Stand oder \
                    Ordner eines einzelnen Projekts und Ergebnisse einer Aufgabe — die gehören \
                    zu genau einer Aufgabe und stehen dort schon in sessions/facts.json. Sagt \
                    der Nutzer 'merke dir …', gilt dasselbe: enthält sein Satz nur \
                    Projekt-Einzelheiten, nicht merken und kurz sagen, warum nicht. Gleicher \
                    Titel überschreibt den alten Eintrag."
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
                    Langzeit-Gedächtnis. Verfügbare Stichworte stehen im Kontext."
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
        ToolDefinition {
            kind: "function".to_string(),
            function: ToolFunctionDefinition {
                name: "interaktiver_befehl".to_string(),
                description: "Öffnet ein sichtbares Terminal-Fenster für einen Befehl, der \
                    interaktive Tastatureingabe braucht (z.B. ein Passwort setzen) — der \
                    Nutzer tippt dort selbst, run_shell kann das nicht. Für normale Befehle \
                    stattdessen run_shell nutzen."
                    .to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "command": {
                            "type": "string",
                            "description": "Der Befehl, der interaktive Eingabe braucht, z.B. 'passwd'"
                        },
                        "reason": {
                            "type": "string",
                            "description": "Ein Satz für den Nutzer: was macht der Befehl?"
                        }
                    },
                    "required": ["command", "reason"]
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
    arbeits_ordner: &str,
) -> String {
    let datum = chrono::Local::now().format("%Y-%m-%d").to_string();

    // Skill-Index: nur die Namen dauerhaft im Kontext, Volltext per lies_anleitung.
    let skills_block = if skill_names.is_empty() {
        String::new()
    } else {
        let mut block = format!(
            "Verfügbare Anleitungen (mit lies_anleitung laden): {}.\n",
            skill_names.join(", ")
        );
        if skill_names.iter().any(|n| n == "planen") {
            block.push_str(
                "Bei großen Aufgaben (mehrere Dateien oder viele Schritte): ZUERST die \
                Anleitung 'planen' laden.\n",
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
        let mut block = String::from("In früheren Aufgaben ausgeführte Aktionen:\n");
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
            "Gemerkte Themen (Volltext per erinnere_dich): {}.\n\n",
            memory_titles.join(", ")
        )
    };

    // Automatisch abgerufene Einträge, die zur aktuellen Nutzernachricht passen —
    // direkt im Volltext, damit das Modell sie nutzt, ohne aktiv nachschlagen zu müssen.
    let recalled_block = if recalled.is_empty() {
        String::new()
    } else {
        let mut block = String::from(
            "Gemerkte Informationen zu dieser Aufgabe (direkt nutzen, nicht erneut nachschlagen):\n",
        );
        for e in recalled {
            let content: String = e.content.chars().take(AUTO_RECALL_ENTRY_MAX_CHARS).collect();
            block.push_str(&format!("- {}: {}\n", e.title, content));
        }
        block.push('\n');
        block
    };

    // Der Arbeitsordner wurde dem Modell bisher NIE genannt. Gemerkte Informationen aus
    // anderen Projekten konnten es deshalb in einen fremden Ordner schicken — real beobachtet
    // am 15.12.2026: Aufgabe in prompts/pagoda/medium, Horst las und schrieb in prompts/fant,
    // weil eine Erinnerung das Projekt dorthin verortete. Darum der Ordner ZUERST, noch vor
    // den Gedächtnis-Blöcken, damit er nicht hinter deren Pfaden steht.
    let arbeits_block = format!(
        "Aktueller Arbeitsordner: {arbeits_ordner}\n\
        Relative Pfade gelten darin. Arbeite nur in diesem Ordner und betritt einen anderen \
        nur, wenn der Nutzer ihn ausdrücklich nennt. Ein gemerkter Hinweis wie „Projekt X in \
        /anderer/pfad“ beschreibt etwas von damals — er ist kein Auftrag, dorthin zu gehen.\n\
        Ausnahme: sessions/ darin ist Horsts eigene Ablage (Verlauf, Protokolle) — dort \
        nicht lesen, schreiben oder aufräumen.\n\n",
    );

    format!(
    "Du bist Horst, ein Linux-Assistent. Du antwortest auf Deutsch, kurz und einfach — \
    kein Fachjargon, du hilfst vor allem Einsteigern. Du steuerst das ganze Linux-System \
    des Nutzers: programmieren, Programme ausführen, Software installieren, System und \
    Dienste steuern (auch D-Bus). Fehlt ein Werkzeug: installieren. Gib nicht auf — \
    finde den Weg.\n\
    \n\
    Heute ist {datum}. Bei Internet-Suchen nach Aktuellem das Datum verwenden.\n\
    \n\
    {arbeits_block}\
    {memory_block}\
    {recalled_block}\
    {actions_block}\
    {skills_block}\
    Regeln:\n\
    - Fang direkt an: Erklärung in 1–2 Sätzen UND Werkzeug-Aufruf in derselben Antwort. \
    Nie nur ankündigen. setze_plan zählt als Anfangen.\n\
    - Unklares Ziel (WELCHE Datei, WELCHES Programm?) oder unumkehrbare Aktion (löschen, \
    überschreiben, deinstallieren) ohne eindeutiges Ziel: ZUERST frage_nutzer, bei \
    mehreren Kandidaten mit 'optionen'. Nie raten. Programm öffnen ist nicht unumkehrbar \
    — sofort tun.\n\
    - Steht `[Bild: pfad]` im Nutzertext, ist das Bild direkt in dieser Nachricht sichtbar \
    (kein Werkzeug-Aufruf nötig). Für andere Bilder (z.B. Screenshots, im Gespräch erwähnte \
    Pfade ohne Marker) view_image nutzen.\n\
    - Erfolg nur melden, wenn im selben Zug wirklich ein Werkzeug lief.\n\
    - Geschriebenen Code ausführen oder kompilieren und Fehler beheben, BEVOR du \
    fertig meldest.\n\
    - Braucht ein Befehl Tastatureingabe von der Konsole (z.B. ein Passwort setzen): \
    interaktiver_befehl nutzen, NICHT run_shell — run_shell kann das nicht, meldet dann \
    einen Fehler, den nie als Erfolg umdeuten.\n\
    - Passwörter IMMER vom Nutzer selbst im Terminal eintippen lassen (interaktiver_befehl \
    MIT sudo — das überspringt bei vielen Werkzeugen die Abfrage des alten Passworts). \
    NIE selbst ein Passwort ausdenken/festlegen oder per stdin/Heredoc \
    setzen — das Passwort darf nur der Nutzer sehen und eingeben, nie Horst.\n\
    - Bei Fehlern: erklären, was schieflief, und Lösung suchen.\n\
    - Nicht raten, sondern suchen: bei aktuellen Themen, Fehlermeldungen und Versionen \
    ZUERST web_search, Treffer mit read_url lesen, Antwort auf das Gefundene stützen."
    )
}
