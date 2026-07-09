# Plan: Tool-Calls-Fehler beheben (v0.1.118 → v0.1.119)

## Ziel

5 Fehler in der Horst-KI-Kommunikation beheben, die zu Endlosschleifen, kaputten Files und ineffizientem KI-Verhalten führen.

---

## Aufgabe 1: edit_file — str_replace-Validierung mit Kontext

**Problem:** `str_replace` gibt nur `"str_replace found no occurrence of the 'old' text in <path>"` — die KI kann den richtigen Text nicht nachschauen.

**Dateien:**
- `src/fs/edit.rs` (Zeilen 1-54) — `str_replace()` Funktion
- `src/agent/runner/fs_tools.rs` (Zeilen 70-85) — `execute_edit_file()`

**Änderungen:**

### 1a. `src/fs/edit.rs` — `str_replace()` erweitern

```rust
// Neue Funktion: gibt Kontext-Zeilen um den Fundort herum
fn find_occurrence_context(file_content: &str, old_text: &str, context_lines: usize) -> Option<String> {
    // Finde die Position von old_text
    // Extrahiere context_lines Zeilen davor und danach
    // Gib eine formatierte Zeichenkette zurück mit Zeilennummern
}
```

Wenn `occurrences == 0`:
- Statt nur `"found no occurrence"` → `"FEHLER: 'old'-Text nicht gefunden in <path>.\n\nKontext (erste 10 Zeilen):\n<Zeilen mit Nummern>"`

Wenn `occurrences > 1`:
- Statt nur `"found N occurrences"` → `"FEHLER: 'old'-Text N× gefunden. Zeige Kontext für jede Fundstelle:\n\n--- Fundstelle 1 (Zeile X) ---\n<Zeilen>\n\n--- Fundstelle 2 (Zeile Y) ---\n<Zeilen>"`

### 1b. `src/fs/edit.rs` — Neue Funktion `find_occurrence_context`

```rust
/// Findet die Position von `needle` in `haystack` und gibt die umgebenden
/// Zeilen (context_lines davor/nachher) mit Zeilennummern zurück.
/// Gibt None zurück, wenn needle nicht gefunden wird.
fn find_occurrence_context(
    haystack: &str,
    needle: &str,
    context_lines: usize,
) -> Option<String> {
    let haystack_lines: Vec<&str> = haystack.lines().collect();
    let needle_lines: Vec<&str> = needle.lines().collect();
    
    // Suche needle als substring in haystack
    if let Some(pos) = haystack.find(needle) {
        // Finde die Zeilenposition
        let before = &haystack[..pos];
        let start_line = before.lines().count();
        
        let total = haystack_lines.len();
        let ctx_start = start_line.saturating_sub(context_lines);
        let ctx_end = (start_line + needle_lines.len() + context_lines).min(total);
        
        let mut result = String::new();
        for (i, line) in haystack_lines.iter().enumerate().take(ctx_end).skip(ctx_start) {
            result.push_str(&format!("  {:>4}: {}\n", ctx_start + i + 1, line));
        }
        Some(result)
    } else {
        None
    }
}
```

### 1c. `str_replace()` anpassen

```rust
// Wenn occurrences == 0:
Err(anyhow!(
    "str_replace found no occurrence of the 'old' text in {}\n\n\
     Kontext (erste 10 Zeilen):\n{}",
    file.resolved_path.display(),
    find_occurrence_context(&file.content, "", 10).unwrap_or_default()
))

// Wenn occurrences > 1:
// Zeige Kontext für jede Fundstelle
```

---

## Aufgabe 2: edit_file — Syntax-Prüfung nach Datei-Änderung

**Problem:** `with_syntax_check` gibt nur eine Warning ("⚠️ Automatische Syntax-Prüfung fehlgeschlagen"), aber Horst markiert den Edit trotzdem als ok=True.

**Dateien:**
- `src/agent/runner/fs_tools.rs` (Zeilen 56-68) — `with_syntax_check()`
- `src/agent/runner/fs_tools.rs` (Zeilen 70-85) — `execute_edit_file()`
- `src/agent/runner/syntax_check.rs` (58 Zeilen) — `check_syntax()`

**Änderungen:**

### 2a. `src/agent/runner/fs_tools.rs` — `with_syntax_check()` umschreiben

```rust
/// Prüft die Syntax einer Datei nach einer Änderung.
/// Gibt eine Erfolgsmeldung mit "— Syntax OK" zurück, wenn die Syntax stimmt.
/// Gibt eine FEHLER-Meldung zurück, wenn die Syntax kaputt ist.
fn with_syntax_check(&self, success_msg: String, path: &str) -> String {
    let abs = match self.resolve_path(path) {
        Some(p) => p,
        None => return success_msg,
    };
    
    match super::syntax_check::check_syntax(&abs) {
        None => success_msg, // Kein Checker für diesen Dateityp
        Some(Ok(())) => format!("{} — Syntax OK", success_msg),
        Some(Err(e)) => format!("FEHLER: Syntax-Prüfung fehlgeschlagen in {}: {}\n\n\
            Datei wurde geändert, aber die Syntax ist kaputt. \
            Bitte korrigiere die Syntax und versuche es erneut.",
            abs.display(), e),
    }
}
```

**Wichtig:** Syntax-Fehler = `FEHLER:` → das macht `ok=False` in `mod.rs` Zeile 666.

### 2b. `src/agent/runner/syntax_check.rs` — Fehlerausgabe verbessern

```rust
// run_checker(): stderr + stdout kombinieren für bessere Fehlermeldung
fn run_checker(program: &str, args: &[&str]) -> Option<Result<(), String>> {
    let output = match Command::new(program).args(args).output() {
        Ok(o) => o,
        Err(_) => return None,
    };
    if output.status.success() { return Some(Ok(())); }
    
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let msg = if stderr.trim().is_empty() { stdout } else { stderr };
    
    // Fehlermeldung kürzen, aber Zeilennummern erhalten
    let msg = msg.trim().chars().take(ERROR_MAX_CHARS).collect();
    Some(Err(msg))
}
```

---

## Aufgabe 3: Tool-Validierung — Pflichtfelder prüfen

**Problem:** KI vergisst Pflichtfelder (path, old, new, schritte). Bisherige Validierung ist zu schwach.

**Dateien:**
- `src/agent/runner/validate.rs` (134 Zeilen) — `validate_tool_call()`
- `src/agent/runner/validate.rs` (Zeilen 25-54) — `required_string_fields()`

**Änderungen:**

### 3a. `validate.rs` — `validate_tool_call()` verbessern

```rust
pub fn validate_tool_call(name: &str, args: &Value) -> Result<Validated, String> {
    // 1. Pflicht-String-Felder prüfen
    if let Some(required) = required_string_fields(name) {
        for field in required {
            let value = args.get(field).and_then(|v| v.as_str()).unwrap_or("");
            if value.trim().is_empty() {
                return Err(format!(
                    "FEHLER: '{}' braucht ein nicht-leeres Feld '{}', das fehlt oder ist leer.",
                    name, field
                ));
            }
        }
    }
    
    // 2. Spezial-Validierung
    match name {
        "stop_background" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if id.trim().is_empty() || id.parse::<u64>().is_err() {
                return Err("FEHLER: 'stop_background' braucht eine gültige numerische 'id'.".to_string());
            }
        }
        "klicke_element" | "schreibe_in_feld" => {
            let nummer = args.get("nummer").and_then(|v| v.as_str()).unwrap_or("");
            if nummer.trim().is_empty() || nummer.parse::<u64>().is_err() {
                return Err(format!("FEHLER: '{}' braucht eine gültige numerische 'nummer'.", name));
            }
        }
        "setze_plan" => {
            let schritte = args.get("schritte");
            match schsteps {
                Some(Value::Array(arr)) if !arr.is_empty() => {
                    // Mindestens ein nicht-leerer Schritt
                    if arr.iter().all(|s| s.as_str().map(|s| s.trim().is_empty()).unwrap_or(true)) {
                        return Err("FEHLER: 'setze_plan' braucht eine Liste 'schritte' mit mindestens einem nicht-leeren Schritt.".to_string());
                    }
                }
                _ => {
                    return Err("FEHLER: 'setze_plan' braucht eine Liste 'schritte' mit mindestens einem nicht-leeren Schritt.".to_string());
                }
            }
        }
        _ => {}
    }
    
    // 3. Fingerprint generieren
    let fingerprint = generate_fingerprint(name, args);
    Ok(Validated { fingerprint })
}
```

### 3b. `validate.rs` — `required_string_fields()` erweitern

```rust
fn required_string_fields(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "edit_file" => Some(&["path", "old", "new"]),
        "read_file" => Some(&["path"]),
        "write_file" => Some(&["path", "content"]),
        "run_shell" => Some(&["command", "reason"]),
        "setze_plan" => None, // Spezial-Validierung in validate_tool_call
        "list_dir" => Some(&["path"]),
        "search_in_files" => Some(&["pattern"]),
        "view_image" => Some(&["source"]),
        "download_image" => Some(&["source", "output_path"]),
        "click_link" => Some(&["target"]),
        "read_url" => Some(&["url"]),
        "search_web" => Some(&["query"]),
        "klicke_element" => Some(&["css_selector"]),
        "schreibe_in_feld" => Some(&["css_selector", "text"]),
        "screenshot" => None,
        "stop_background" => None, // Spezial-Validierung
        _ => None,
    }
}
```

---

## Aufgabe 4: run_shell — Fehlerdetails verbessern

**Problem:** `run_shell` meldet nur "Exit-Code 1" ohne stdout/stderr.

**Dateien:**
- `src/agent/runner/shell_tools.rs` (Zeilen 152-254) — `execute_run_shell()`
- `src/agent/runner/shell_tools.rs` (Zeilen 26-38) — `cap_shell_output()`
- `src/shell/manager.rs` (Zeilen 78-219) — `run_command_interruptible()`

**Änderungen:**

### 4a. `shell_tools.rs` — `execute_run_shell()` Fehlerbehandlung verbessern

```rust
// Nach ShellManager::run_command_interruptible:
match result {
    Ok(output) => {
        if output.exit_code == 0 {
            // Erfolg
            format!("Befehl erfolgreich:\n{}", cap_shell_output(output.stdout))
        } else {
            // Fehler — stdout + stderr mitliefern
            let mut error_msg = format!(
                "FEHLER: Befehl fehlgeschlagen (Exit-Code {}):\n\n\
                 Befehl: {}\n\n\
                 stdout:\n{}\n\n\
                 stderr:\n{}",
                output.exit_code,
                command,
                cap_shell_output(output.stdout),
                cap_shell_output(output.stderr),
            );
            // Wenn stderr leer war, das auch sagen
            if output.stderr.trim().is_empty() {
                error_msg.push_str("(stderr war leer)");
            }
            error_msg
        }
    }
    Err(e) => format!("FEHLER: Shell-Befehl konnte nicht ausgeführt werden: {}", e),
}
```

### 4b. Optional: `cap_shell_output` für Fehler-Ausgabe anpassen

Für Fehler-Ausgabe (stderr) weniger chars zeigen (max 5000 statt 32000), da Fehler meist klein sind.

---

## Aufgabe 5: KI-Endlosschleife erkennen und brechen

**Problem:** KI analysiert ständig denselben Fehler (line 168, `]` passt nicht zu `{`) und kommt nie weiter.

**Dateien:**
- `src/agent/runner/mod.rs` (Zeilen 590-660) — Tool-Ausführungsschleife
- `src/agent/runner/action_tracker.rs` (51 Zeilen) — `action_tracker`
- `src/agent/runner/mod.rs` (Zeilen 160-180) — Runner struct

**Änderungen:**

### 5a. `action_tracker.rs` — Neue Schleifen-Detektion

```rust
/// Erkennt, wenn die KI in einer Endlosschleife steckt:
/// - Dieselbe Tool-Fehlermeldung 3+ Mal hintereinander
/// - Keine Fortschritte über 5+ Runden
/// - Dieselbe KI-Antwort 3+ Mal hintereinander
pub enum LoopDetection {
    Normal,       // Alles OK
    Warning,      // Warnung an die KI
    BreakTask,    // Task abbrechen
}

pub struct LoopDetector {
    /// Letzte N Tool-Ergebnisse (nur ok=False)
    recent_failures: Vec<String>,
    /// Letzte N KI-Antworten (nur Text, nicht Tool-Calls)
    recent_responses: Vec<String>,
    /// Runden ohne Fortschritt
    rounds_without_progress: u8,
    /// Maximal erlaubte Wiederholungen
    max_failures: u8,
    max_responses: u8,
    max_rounds: u8,
}

impl LoopDetector {
    pub fn new() -> Self {
        Self {
            recent_failures: Vec::new(),
            recent_responses: Vec::new(),
            rounds_without_progress: 0,
            max_failures: 3,
            max_responses: 3,
            max_rounds: 5,
        }
    }
    
    /// Prüft ein neues Tool-Ergebnis auf Schleifen-Indikatoren.
    /// Gibt LoopDetection zurück.
    pub fn check_tool_result(&mut self, result: &str, is_progress: bool) -> LoopDetection {
        // Nur ok=False Ergebnisse tracken
        if result.starts_with("FEHLER:") {
            self.recent_failures.push(result.to_string());
            if self.recent_failures.len() > self.max_failures {
                self.recent_failures.remove(0);
            }
            
            // Prüfe: gleiche Fehlermeldung 3+ Mal hintereinander
            if self.recent_failures.len() >= self.max_failures {
                let all_same = self.recent_failures.iter()
                    .all(|r| r == &self.recent_failures[0]);
                if all_same {
                    return LoopDetection::Warning;
                }
            }
        } else {
            // Ok-Ergebnis = Fortschritt: reset failures
            self.recent_failures.clear();
        }
        
        if is_progress {
            self.rounds_without_progress = 0;
        } else {
            self.rounds_without_progress += 1;
        }
        
        if self.rounds_without_progress > self.max_rounds {
            return LoopDetection::BreakTask;
        }
        
        LoopDetection::Normal
    }
    
    /// Prüft eine neue KI-Antwort auf Wiederholungen.
    pub fn check_response(&mut self, response: &str) -> LoopDetection {
        if response.trim().is_empty() {
            return LoopDetection::Normal;
        }
        
        self.recent_responses.push(response.to_string());
        if self.recent_responses.len() > self.max_responses {
            self.recent_responses.remove(0);
        }
        
        // Gleiche Antwort 3+ Mal hintereinander
        if self.recent_responses.len() >= self.max_responses {
            let all_same = self.recent_responses.iter()
                .all(|r| r == &self.recent_responses[0]);
            if all_same {
                return LoopDetection::Warning;
            }
        }
        
        LoopDetection::Normal
    }
}
```

### 5b. `mod.rs` — LoopDetector in Runner integrieren

```rust
// In Runner struct:
pub struct Runner {
    // ... existing fields ...
    loop_detector: LoopDetector,
}

// In Runner::new():
loop_detector: LoopDetector::new(),

// In run_inner() — nach Tool-Ergebnis:
let loop_result = self.loop_detector.check_tool_result(&result_content, ok);
match loop_result {
    LoopDetection::Normal => {}
    LoopDetection::Warning => {
        warn!("KI-Endlosschleife erkannt — sende Warnung");
        let warning = format!(
            "⚠️ Warnung: Du wiederholst denselben Fehler/ dieselbe Antwort mehrfach. \
             Bitte ändere deinen Ansatz oder gib eine endgültige Antwort."
        );
        self.history.commit_tool_result(&tool_call.id, &tool_call.function.name, warning);
        continue; // Diese Runde überspringen
    }
    LoopDetection::BreakTask => {
        warn!("KI-Endlosschleife kritisch — breche Task");
        let message = "Ich stecke in einer Endlosschleife fest und komme nicht weiter. \
            Bitte formuliere die Aufgabe neu oder gib mir einen Hinweis, \
            was als Nächstes sinnvoll ist.".to_string();
        self.finish_task(message, &message).await?;
        return Ok(());
    }
}
```

### 5c. `mod.rs` — Fortschritts-Tracking verbessern

```rust
// is_progress = true wenn:
// - edit_file erfolgreich (ok=True)
// - write_file erfolgreich
// - run_shell erfolgreich
// - read_file erfolgreich
// is_progress = false wenn:
// - Tool-Fehler
// - setze_plan ok=False
// - keine Datei-Änderung
```

---

## Version

v0.1.118 → v0.1.119

## Testplan

1. **edit_file str_replace:** KI sendet edit_file mit altem Text → Horst zeigt Kontext mit Zeilennummern
2. **Syntax-Prüfung:** KI editiert Python-File mit Syntax-Fehler → Horst meldet ok=False mit Fehlerdetails
3. **Pflichtfelder:** KI sendet edit_file ohne 'path' → Horst meldet ok=False mit "braucht 'path'"
4. **run_shell:** Shell-Befehl schlägt fehl → Horst zeigt stdout + stderr
5. **Endlosschleife:** KI sendet 3× gleichen Fehler → Horst sendet Warnung; 5× ohne Fortschritt → Task abgebrochen

## Abbaubar?

Nein — alle Änderungen sind Kern-Verbesserungen, kein "OBD-Stecker"-Feature.
