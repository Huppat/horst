//! Automatische Syntax-Prüfung nach write_file/edit_file an Code-Dateien.
//!
//! Fängt kaputte Edits sofort im Tool-Ergebnis ab, statt sie erst beim (womöglich nie
//! erfolgenden) Ausführen auffallen zu lassen. Bewusst nur billige, reine Parser-Checks —
//! kein Kompilieren, keine Projektkontexte. Fehlt das jeweilige Prüfwerkzeug auf dem
//! System, wird still übersprungen (kein verwirrender Fehler für das Modell).

use std::path::Path;
use std::process::Command;

/// Zeichen-Obergrenze für die Fehlermeldung im Tool-Ergebnis.
const ERROR_MAX_CHARS: usize = 1500;

/// Prüft die Syntax einer Datei, falls es für ihren Typ einen billigen Check gibt.
/// `None` = kein Check verfügbar (unbekannter Typ oder Werkzeug fehlt),
/// `Some(Ok(()))` = Syntax in Ordnung, `Some(Err(meldung))` = Fehler mit Meldung.
pub fn check_syntax(path: &Path) -> Option<Result<(), String>> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "py" => run_checker(
            "python3",
            &[
                "-c",
                "import ast,sys; ast.parse(open(sys.argv[1],encoding='utf-8').read(),sys.argv[1])",
                path.to_str()?,
            ],
        ),
        // Hinter dem node-Ergebnis steht der Klammer-Bericht: `node --check` nennt nur die
        // Stelle, an der der Rest nicht mehr zum Offenen passt, und die liegt bei
        // Datenstrukturen meist weit hinter dem eigentlichen Tippfehler.
        "js" | "mjs" | "cjs" => match run_checker("node", &["--check", path.to_str()?]) {
            Some(Err(meldung)) => Some(Err(mit_klammerbericht(meldung, path))),
            sonst => sonst,
        },
        "sh" | "bash" => run_checker("bash", &["-n", path.to_str()?]),
        "json" => Some(check_json(path).map_err(|meldung| mit_klammerbericht(meldung, path))),
        _ => None,
    }
}

/// Führt ein Prüfwerkzeug aus. Startet es gar nicht erst (`None`), wenn das Programm
/// fehlt — nur ein echtes Prüf-Ergebnis zählt.
fn run_checker(program: &str, args: &[&str]) -> Option<Result<(), String>> {
    let output = match Command::new(program).args(args).output() {
        Ok(o) => o,
        Err(_) => return None, // Werkzeug nicht installiert → still überspringen
    };
    if output.status.success() {
        return Some(Ok(()));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let msg = if stderr.trim().is_empty() { stdout } else { stderr };
    Some(Err(msg.trim().chars().take(ERROR_MAX_CHARS).collect()))
}

/// JSON direkt in Rust parsen — kein Subprozess nötig.
fn check_json(path: &Path) -> Result<(), String> {
    let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str::<serde_json::Value>(&content)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Hängt einer Prüfmeldung, die eine Klammerverletzung hat, den Klammer-Bericht bei.
fn mit_klammerbericht(meldung: String, pfad: &Path) -> String {
    let Ok(inhalt) = std::fs::read_to_string(pfad) else {
        return meldung;
    };
    match klammerbericht(&inhalt) {
        Some(spruch) => format!("{meldung}\n\nKlammer-Bericht: {spruch}"),
        None => meldung,
    }
}

/// Ein Scanner-Zustand: Position, Zeichenzeiger und das vorhergehende Code-Zeichen.
struct Scannung {
    position: Position,
    n: usize,
    vorher: Option<char>,
}

impl Scannung {
    /// Verzehrt ein Zeichen und zieht Zeile/Spalte nach.
    fn verzehre(&mut self, c: char) {
        if c == '\n' {
            self.position.zeile += 1;
            self.position.spalte = 1;
        } else {
            self.position.spalte += 1;
        }
        self.n += 1;
    }
}

#[derive(Clone, Copy)]
struct Position {
    zeile: usize,
    spalte: usize,
}

#[derive(Clone, Copy)]
struct Fundstelle {
    offner: char,
    zeile: usize,
    spalte: usize,
}

/// Sagt bei js/Json, welche Klammer als erste nicht zusammenpasst — samt Zeile und Spalte
/// der zugehörigen Öffnung.
///
/// Gebaut wurde dieser Bericht über folgenden Vorfall: Live am 19.12.2026 schrieb Horst eine
/// Datendatei mit 23 000 Zeichen und bekam als Auskunft nur `Unexpected token ';'` an einer
/// Zeile mit `];`. Daraufhin hielt er die ganze Verschachtelung für falsch und schrieb die
/// Datei zweimal komplett neu — dabei war eine einzige Klammer vertauscht
/// (`['Wirtschaft', …, 'Stadtbild');`). Mit dem einen Satz hier kann er stattdessen eine
/// Stelle setzen, statt 90 Sekunden lang die ganze Datei zu wiederholen.
///
/// Was außen vor bleibt: Zeichenketten, Kommentare, Maskierungen und Regex-Blitern. In
/// Template-Littern (Backticks) wird bis zum schließenden Backtick gelesen; Klammern in
/// einem `${ … }` zählen deshalb nicht mit.
fn klammerbericht(inhalt: &str) -> Option<String> {
    let zeichen: Vec<char> = inhalt.chars().collect();
    let mut offen: Vec<Fundstelle> = Vec::new();
    let mut scannung = Scannung {
        position: Position { zeile: 1, spalte: 1 },
        n: 0,
        vorher: None,
    };

    while scannung.n < zeichen.len() {
        let c = zeichen[scannung.n];
        let hier = scannung.position;

        if c == '\n' {
            scannung.verzehre(c);
            continue;
        }
        // Zeilenkommer bis zum Zeilenende — das Ende selbst holt die nächste Runde.
        if c == '/' && zeichen.get(scannung.n + 1) == Some(&'/') {
            while scannung.n < zeichen.len() && zeichen[scannung.n] != '\n' {
                scannung.verzehre(zeichen[scannung.n]);
            }
            continue;
        }
        // Blockommer bis einschließlich `*/`.
        if c == '/' && zeichen.get(scannung.n + 1) == Some(&'*') {
            scannung.verzehre('/');
            scannung.verzehre('*');
            while scannung.n < zeichen.len() {
                if zeichen[scannung.n] == '*' && zeichen.get(scannung.n + 1) == Some(&'/') {
                    scannung.verzehre('*');
                    scannung.verzehre('/');
                    break;
                }
                scannung.verzehre(zeichen[scannung.n]);
            }
            continue;
        }
        // Zeichenkette: bis zum schließenden Zeichen derselben Art, Maskierungen weiter.
        if matches!(c, '\'' | '"' | '`') {
            let markierung = c;
            scannung.verzehre(c);
            while scannung.n < zeichen.len() {
                let folge = zeichen[scannung.n];
                scannung.verzehre(folge);
                if folge == '\\' {
                    if scannung.n < zeichen.len() {
                        let maskiertes = zeichen[scannung.n];
                        scannung.verzehre(maskiertes);
                    }
                    continue;
                }
                if folge == markierung {
                    break;
                }
            }
            scannung.vorher = Some(markierung);
            continue;
        }
        // Regex-Bitler: nur, wenn an der vorherigen Stelle ein Bitler-Auftakt stehen kann.
        if c == '/' && regexanfang_zulaessig(scannung.vorher) {
            scannung.verzehre('/');
            while scannung.n < zeichen.len() && zeichen[scannung.n] != '\n' {
                let folge = zeichen[scannung.n];
                scannung.verzehre(folge);
                if folge == '\\' {
                    if scannung.n < zeichen.len() {
                        let maskiertes = zeichen[scannung.n];
                        scannung.verzehre(maskiertes);
                    }
                    continue;
                }
                if folge == '[' {
                    // Zeichenklasse: ihre Klammern gehören zum Bitler.
                    while scannung.n < zeichen.len() && zeichen[scannung.n] != '\n' {
                        let innen = zeichen[scannung.n];
                        scannung.verzehre(innen);
                        if innen == '\\' {
                            if scannung.n < zeichen.len() {
                                let maskiertes = zeichen[scannung.n];
                                scannung.verzehre(maskiertes);
                            }
                            continue;
                        }
                        if innen == ']' {
                            break;
                        }
                    }
                    continue;
                }
                if folge == '/' {
                    break;
                }
            }
            scannung.vorher = Some('\'');
            continue;
        }
        if ist_offner(c) {
            offen.push(Fundstelle {
                offner: c,
                zeile: hier.zeile,
                spalte: hier.spalte,
            });
            scannung.verzehre(c);
            continue;
        }
        if ist_schließer(c) {
            match offen.last().copied() {
                Some(f) if erwartet(f.offner) == c => {
                    offen.pop();
                }
                Some(f) => {
                    let offner = f.offner;
                    let offner_zeile = f.zeile;
                    let offner_spalte = f.spalte;
                    let erwartung = erwartet(offner);
                    return Some(format!(
                        "Zeile {zeile}, Spalte {spalte}: `{schließer}` passt nicht — die offene \
                         `{offner}` aus Zeile {offner_zeile}, Spalte {offner_spalte} muss mit \
                         `{erwartung}` geschlossen werden.",
                        zeile = hier.zeile,
                        spalte = hier.spalte,
                        schließer = c,
                    ));
                }
                None => {
                    return Some(format!(
                        "Zeile {zeile}, Spalte {spalte}: `{schließer}` ohne passende Öffnung.",
                        zeile = hier.zeile,
                        spalte = hier.spalte,
                        schließer = c,
                    ));
                }
            }
            scannung.verzehre(c);
            continue;
        }
        if !c.is_whitespace() {
            scannung.vorher = Some(c);
        }
        scannung.verzehre(c);
    }

    if let Some(f) = offen.first() {
        let innerste = offen[offen.len() - 1];
        return Some(format!(
            "Bis zum Dateiende offen: `{offner}` in Zeile {zeile}, Spalte {spalte} — {anzahl} \
             Klammern offen, die innerste `{innerOffner}` in Zeile {innerZeile}, Spalte \
             {innerSpalte}.",
            offner = f.offner,
            zeile = f.zeile,
            spalte = f.spalte,
            anzahl = offen.len(),
            innerOffner = innerste.offner,
            innerZeile = innerste.zeile,
            innerSpalte = innerste.spalte,
        ));
    }
    None
}

fn ist_offner(c: char) -> bool {
    matches!(c, '(' | '[' | '{')
}

fn ist_schließer(c: char) -> bool {
    matches!(c, ')' | ']' | '}')
}

fn erwartet(offner: char) -> char {
    match offner {
        '(' => ')',
        '[' => ']',
        _ => '}',
    }
}

/// Nach diesen Zeichen darf ein `/` ein Regex-Bitler einleiten — nach einem Namen oder
/// einer schließenden Klammer dagegen ist es eine Division und damit harmlos.
fn regexanfang_zulaessig(vorher: Option<char>) -> bool {
    match vorher {
        None => true,
        Some(c) => "(,=:;[!&|?{}+-*%<>~^".contains(c),
    }
}
