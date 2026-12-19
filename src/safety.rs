//! Hard-coded safety rules for the local system agent.
//!
//! Horst does not use allow/deny permission files. Commands are allowed by
//! default. The only command-policy block here is catastrophic recursive
//! deletion of the root filesystem. Sudo detection is kept separately so the
//! task can authenticate once through the real local terminal prompt.

fn split_shell_segments(command: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in command.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }

        if ch == '\\' && quote != Some('\'') {
            current.push(ch);
            escaped = true;
            continue;
        }

        if let Some(active_quote) = quote {
            current.push(ch);
            if ch == active_quote {
                quote = None;
            }
            continue;
        }

        if ch == '\'' || ch == '"' {
            quote = Some(ch);
            current.push(ch);
            continue;
        }

        if matches!(ch, '|' | ';' | '&' | '>' | '<') {
            if !current.trim().is_empty() {
                segments.push(current.trim().to_string());
            }
            current.clear();
        } else {
            current.push(ch);
        }
    }

    if !current.trim().is_empty() {
        segments.push(current.trim().to_string());
    }

    segments
}

fn tokenize_shell_words(segment: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in segment.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }

        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }

        if let Some(active_quote) = quote {
            if ch == active_quote {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }

        if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }

    if escaped {
        current.push('\\');
    }
    if !current.is_empty() {
        words.push(current);
    }

    words
}

fn command_basename(command: &str) -> &str {
    command.rsplit('/').next().unwrap_or(command)
}

fn is_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
        && name
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
}

fn skip_sudo_options(tokens: &[String], mut index: usize) -> usize {
    while index < tokens.len() {
        let token = tokens[index].as_str();
        if token == "--" {
            return index + 1;
        }
        if !token.starts_with('-') || token == "-" {
            break;
        }

        let consumes_next = matches!(
            token,
            "-u" | "--user"
                | "-g" | "--group"
                | "-h" | "--host"
                | "-p" | "--prompt"
                | "-C" | "--close-from"
                | "-T" | "--command-timeout"
                | "-R" | "--chroot"
        );
        index += 1;
        if consumes_next && index < tokens.len() {
            index += 1;
        }
    }
    index
}

fn effective_command_index(tokens: &[String]) -> Option<usize> {
    let mut index = 0;
    while index < tokens.len() && is_assignment(&tokens[index]) {
        index += 1;
    }

    loop {
        let token = tokens.get(index)?;
        match command_basename(token) {
            "sudo" => {
                index = skip_sudo_options(tokens, index + 1);
            }
            "env" => {
                index += 1;
                while index < tokens.len()
                    && (tokens[index].starts_with('-') || is_assignment(&tokens[index]))
                {
                    index += 1;
                }
            }
            "command" | "nohup" => index += 1,
            // `timeout 90 brave …` — die Flag-Argumente und die Dauer gehören zu timeout
            // selbst, das eigentliche Programm kommt danach. Ohne dieses Überspringen
            // sähe ein kontrollierter Start aus wie kein Start.
            "timeout" => {
                index += 1;
                while index < tokens.len() && tokens[index].starts_with('-') {
                    index += 1;
                }
                if index < tokens.len() {
                    index += 1;
                }
            }
            _ => return Some(index),
        }
    }
}

fn shell_script_argument<'a>(tokens: &'a [String], command_index: usize) -> Option<&'a str> {
    let shell = command_basename(tokens.get(command_index)?);
    if !matches!(shell, "sh" | "bash" | "dash" | "zsh" | "ksh") {
        return None;
    }

    let mut index = command_index + 1;
    while index < tokens.len() {
        let token = tokens[index].as_str();
        if token == "-c"
            || token == "--command"
            || (token.starts_with('-')
                && !token.starts_with("--")
                && token[1..].chars().any(|ch| ch == 'c'))
        {
            return tokens.get(index + 1).map(String::as_str);
        }
        index += 1;
    }
    None
}

fn lexical_absolute_path(token: &str) -> Option<String> {
    if !token.starts_with('/') || token.chars().any(|ch| matches!(ch, '*' | '?' | '[' | ']' | '{' | '}')) {
        return None;
    }

    let mut parts: Vec<&str> = Vec::new();
    for part in token.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                let _ = parts.pop();
            }
            other => parts.push(other),
        }
    }

    if parts.is_empty() {
        Some("/".to_string())
    } else {
        Some(format!("/{}", parts.join("/")))
    }
}

fn is_root_wide_target(token: &str) -> bool {
    let trimmed = token.trim();
    if matches!(trimmed, "/" | "/*" | "/**" | "/.*" | "/.??*" | "/{*,.*}") {
        return true;
    }

    let root_level_glob = trimmed
        .strip_prefix('/')
        .is_some_and(|rest| {
            !rest.contains('/')
                && rest
                    .chars()
                    .any(|ch| matches!(ch, '*' | '?' | '[' | ']' | '{' | '}'))
        });

    root_level_glob || lexical_absolute_path(trimmed).as_deref() == Some("/")
}

fn segment_is_forbidden_root_delete(segment: &str) -> bool {
    let tokens = tokenize_shell_words(segment);
    let Some(command_index) = effective_command_index(&tokens) else {
        return false;
    };

    if let Some(script) = shell_script_argument(&tokens, command_index) {
        return is_forbidden_root_delete(script);
    }

    if command_basename(&tokens[command_index]) != "rm" {
        return false;
    }

    let arguments = &tokens[command_index + 1..];
    let has_recursive = arguments.iter().any(|token| {
        token == "--recursive"
            || (token.starts_with('-')
                && !token.starts_with("--")
                && token[1..].chars().any(|ch| ch == 'r' || ch == 'R'))
    });
    let targets_root = arguments.iter().any(|token| is_root_wide_target(token));

    has_recursive && targets_root
}

/// True only for catastrophic recursive removal of the root filesystem or a
/// root-wide glob. Normal file and directory deletion remains allowed.
pub fn is_forbidden_root_delete(command: &str) -> bool {
    split_shell_segments(command)
        .iter()
        .any(|segment| segment_is_forbidden_root_delete(segment))
}

fn segment_targets_llama_port(tokens: &[String]) -> bool {
    tokens.iter().any(|token| {
        let lower = token.to_ascii_lowercase();
        lower.contains("8080") || lower.contains("llama")
    })
}

fn segment_uses_process_killer(tokens: &[String], command_index: usize) -> bool {
    let base = command_basename(&tokens[command_index]);
    if matches!(base, "kill" | "pkill" | "killall" | "fuser") {
        return true;
    }
    // `lsof -ti:8080 | xargs kill` and friends.
    if base == "xargs" {
        return tokens[command_index + 1..]
            .iter()
            .any(|token| matches!(command_basename(token), "kill" | "pkill" | "killall"));
    }
    // `docker kill llama`
    if base == "docker" {
        return tokens.get(command_index + 1).map(|t| command_basename(t)) == Some("kill");
    }
    false
}

fn segment_is_forbidden_root_scan(segment: &str) -> bool {
    let tokens = tokenize_shell_words(segment);
    let Some(command_index) = effective_command_index(&tokens) else {
        return false;
    };

    if let Some(script) = shell_script_argument(&tokens, command_index) {
        return is_forbidden_root_scan(script);
    }

    let base = command_basename(&tokens[command_index]);
    let arguments = &tokens[command_index + 1..];

    match base {
        // `find /` (oder `/*`, `/**`, ...) durchkämmt das komplette Dateisystem inkl.
        // aller Mounts in einem Rutsch — bei einem frisch gespiegelten Zweit-System auf
        // einer externen Platte reicht das, um die Maschine minutenlang komplett
        // einfrieren zu lassen (I/O-Stall über den ganzen Desktop hinweg).
        "find" => arguments.iter().any(|token| is_root_wide_target(token)),
        // `grep -r /` bzw. `-R` hat dieselbe Charakteristik.
        "grep" => {
            let has_recursive = arguments.iter().any(|token| {
                token == "--recursive"
                    || (token.starts_with('-')
                        && !token.starts_with("--")
                        && token[1..].chars().any(|ch| ch == 'r' || ch == 'R'))
            });
            has_recursive && arguments.iter().any(|token| is_root_wide_target(token))
        }
        _ => false,
    }
}

/// True for unbounded rekursive Suchen über das gesamte Dateisystem (`find /`,
/// `grep -r /`, ...). Solche Scans laufen über alle Mounts hinweg — inklusive
/// gerade erst gespiegelter Zweit-Systeme auf externen Platten — und können den
/// Desktop für Minuten komplett einfrieren. Gezielte Suchen in einzelnen
/// Unterordnern (`find ~/Dokumente ...`) bleiben erlaubt.
pub fn is_forbidden_root_scan(command: &str) -> bool {
    split_shell_segments(command)
        .iter()
        .any(|segment| segment_is_forbidden_root_scan(segment))
}

/// True if the command tries to kill the llama-server or "free" port 8080, e.g.
/// `kill $(lsof -t -i:8080)`, `fuser -k 8080/tcp`, `lsof -ti:8080 | xargs kill` or
/// `pkill -f llama-server`. Killing port 8080 takes down the local LLM backend, so
/// it is hard-blocked. Merely talking to the port (`curl localhost:8080`) or
/// listing it (`lsof -i:8080`) stays allowed.
pub fn is_forbidden_llama_kill(command: &str) -> bool {
    let mut uses_killer = false;
    let mut targets = false;

    for segment in split_shell_segments(command) {
        let tokens = tokenize_shell_words(&segment);
        let Some(command_index) = effective_command_index(&tokens) else {
            continue;
        };

        if let Some(script) = shell_script_argument(&tokens, command_index) {
            if is_forbidden_llama_kill(script) {
                return true;
            }
        }

        if segment_uses_process_killer(&tokens, command_index) {
            uses_killer = true;
        }
        if segment_targets_llama_port(&tokens) {
            targets = true;
        }
    }

    uses_killer && targets
}

fn segment_is_forbidden_session_killer(segment: &str) -> bool {
    let tokens = tokenize_shell_words(segment);
    let Some(command_index) = effective_command_index(&tokens) else {
        return false;
    };

    if let Some(script) = shell_script_argument(&tokens, command_index) {
        if is_forbidden_session_killer(script) {
            return true;
        }
    }

    let base = command_basename(&tokens[command_index]);

    // Direct shutdown/reboot/poweroff/halt
    if matches!(base, "shutdown" | "poweroff" | "halt" | "reboot") {
        return true;
    }

    // Desktop session quit/logout commands — harte Sperre: diese Befehle melden den Nutzer
    // SOFORT ab, ohne Bestätigung oder Warnung. Nur die "-quit"-Varianten fragen nach
    // (die sind hier NICHT).
    if matches!(
        base,
        "gnome-session-logout"
            | "cinnamon-session-logout"
            | "mate-session-logout"
            | "lxsession-logout"
            | "gnome-session-quit"
            | "cinnamon-session-quit"
            | "xfce4-session-logout"
            | "lxde-logout"
            | "lxqt-leave"
            | "mate-session-save"
            | "kde-logout"
    ) {
        return true;
    }

    // dm-tool switch-to-greeter (LightDM)
    if base == "dm-tool" {
        if tokens
            .get(command_index + 1)
            .map(String::as_str)
            == Some("switch-to-greeter")
        {
            return true;
        }
    }

    // loginctl terminate-*/kill-* — killt Sessions, Users oder Seats (alle Prozesse).
    // terminate-seat ist besonders gefährlich: beendet ALLE Sessions auf einem Seat.
    if base == "loginctl" {
        if let Some(subcmd) = tokens.get(command_index + 1) {
            if matches!(
                subcmd.as_str(),
                "terminate-session" | "kill-session"
                    | "terminate-user" | "kill-user"
                    | "terminate-seat"
            ) {
                return true;
            }
        }
    }

    // systemctl poweroff/reboot/halt/suspend, und
    // systemctl --user stop/restart Desktop-Session-Targets (sofortige Abmeldung).
    // Fängt Cinnamon, GNOME, KDE/Plasma, XFCE, LXQt, LXDE, MATE ab.
    if base == "systemctl" {
        let args = &tokens[command_index + 1..];
        let non_flags: Vec<&str> = args
            .iter()
            .filter(|t| !t.starts_with('-'))
            .map(String::as_str)
            .collect();
        if non_flags
            .iter()
            .any(|s| matches!(*s, "poweroff" | "reboot" | "halt" | "suspend"))
        {
            return true;
        }
        // Desktop-Session-Target killen: `systemctl --user stop cinnamon-session.target` etc.
        if non_flags.contains(&"stop") || non_flags.contains(&"restart") {
            if args.iter().any(|t| {
                let lower = t.to_ascii_lowercase();
                lower.contains("graphical-session")
                    || lower.contains("cinnamon-session")
                    || lower.contains("gnome-session")
                    || lower.contains("plasma-workspace")
                    || lower.contains("kde-plasma-workspace")
                    || lower.contains("xfce4-session")
                    || lower.contains("lxqt-session")
                    || lower.contains("lxde-session")
                    || lower.contains("mate-session")
                    || lower.contains("sway")
            }) {
                return true;
            }
        }
    }

    // kill -9 -1 / kill -KILL -1: PID -1 means all own processes.
    // The first -<n> token after `kill` is the signal; any subsequent -1 is the PID group.
    if base == "kill" {
        let args = &tokens[command_index + 1..];
        let mut signal_seen = false;
        for arg in args {
            let is_signal_flag = arg.starts_with('-')
                && arg.len() > 1
                && arg[1..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if is_signal_flag && !signal_seen {
                signal_seen = true;
                continue;
            }
            if arg == "-1" {
                return true;
            }
        }
    }

    // pkill -u / -U (target user — kills all matching processes, causes logout)
    if base == "pkill" {
        let args = &tokens[command_index + 1..];
        let has_user_flag = args.iter().any(|t| {
            t == "-u"
                || t == "-U"
                || t == "--uid"
                || t == "--euid"
                || (t.starts_with('-')
                    && !t.starts_with("--")
                    && t[1..].chars().any(|c| c == 'u' || c == 'U'))
        });
        if has_user_flag {
            return true;
        }
    }

    // killall -u / --user
    if base == "killall" {
        let args = &tokens[command_index + 1..];
        if args.iter().any(|t| t == "-u" || t == "--user") {
            return true;
        }
    }

    // Fenstermanager/Compositor mit --replace: ersetzt live den in der aktuellen
    // Sitzung laufenden Compositor — kann die eigene grafische Oberfläche (auch
    // Horsts Electron-UI) zum Einfrieren bringen. Live beobachtet am 13.07.2026:
    // ein "cinnamon --replace"-Testlauf legte den kompletten Desktop lahm.
    if matches!(
        base,
        "cinnamon" | "gnome-shell" | "mutter" | "metacity" | "marco" | "xfwm4"
            | "kwin_x11" | "kwin_wayland" | "kwin" | "compiz" | "openbox" | "fluxbox"
    ) && tokens[command_index + 1..].iter().any(|t| t == "--replace") {
        return true;
    }

    // Session-Launcher: starten eine komplette neue grafische Sitzung/einen neuen
    // Compositor über die laufende Sitzung hinweg — genauso riskant wie --replace,
    // auch ohne das Flag (z.B. `cinnamon-launcher` ruft intern `cinnamon --replace` auf).
    if matches!(
        base,
        "cinnamon-launcher" | "cinnamon-session" | "gnome-session" | "mate-session"
            | "xfce4-session" | "lxsession" | "startx" | "xinit" | "startlxde"
            | "startplasma-x11" | "startplasma-wayland"
    ) {
        return true;
    }

    false
}

/// True if the command could terminate OR replace the user's login session or the
/// whole system — e.g. `shutdown`, `loginctl terminate-session`, `pkill -u <nutzer>`,
/// `kill -9 -1`, `gnome-session-quit`, `cinnamon --replace`, `cinnamon-launcher`.
/// Hard-blocked; no override.
pub fn is_forbidden_session_killer(command: &str) -> bool {
    split_shell_segments(command)
        .iter()
        .any(|segment| segment_is_forbidden_session_killer(segment))
}

/// Detect sudo in a real command position, including shell `-c` wrappers.
pub fn command_uses_sudo(command: &str) -> bool {
    split_shell_segments(command).iter().any(|segment| {
        let tokens = tokenize_shell_words(segment);
        let Some(command_index) = effective_command_index(&tokens) else {
            return false;
        };

        if tokens
            .iter()
            .take(command_index + 1)
            .any(|token| command_basename(token) == "sudo")
        {
            return true;
        }

        shell_script_argument(&tokens, command_index)
            .is_some_and(command_uses_sudo)
    })
}

/// Erkennt „wichtige" Befehle, bei denen Horst trotz Vollzugriff vorher nachfragen soll:
/// Software installieren/entfernen und Datenträger-Eingriffe. Alles andere läuft ohne
/// Nachfrage. (Harte Sperren wie rm -rf / bleiben davon unberührt und blockieren ganz.)
pub fn command_needs_confirmation(command: &str) -> bool {
    split_shell_segments(command)
        .iter()
        .any(|segment| segment_needs_confirmation(segment))
}

fn segment_needs_confirmation(segment: &str) -> bool {
    let tokens = tokenize_shell_words(segment);
    let Some(command_index) = effective_command_index(&tokens) else {
        return false;
    };

    // Verschachtelte Shell-Skripte (bash -c "...") rekursiv prüfen.
    if let Some(script) = shell_script_argument(&tokens, command_index) {
        if command_needs_confirmation(script) {
            return true;
        }
    }

    let base = command_basename(&tokens[command_index]).to_ascii_lowercase();
    let sub = tokens
        .get(command_index + 1)
        .map(|t| command_basename(t).to_ascii_lowercase());

    match base.as_str() {
        // Paketverwaltung — nur die verändernden Unterbefehle.
        "apt" | "apt-get" | "aptitude" | "dnf" | "yum" | "zypper" => matches!(
            sub.as_deref(),
            Some("install" | "remove" | "purge" | "upgrade" | "full-upgrade"
                | "dist-upgrade" | "autoremove" | "reinstall")
        ),
        "dpkg" => tokens
            .iter()
            .any(|t| matches!(t.as_str(), "-i" | "--install" | "-r" | "--remove" | "-P" | "--purge")),
        "snap" => matches!(sub.as_deref(), Some("install" | "remove")),
        "flatpak" => matches!(sub.as_deref(), Some("install" | "uninstall" | "remove")),
        "pacman" => tokens
            .iter()
            .any(|t| t.starts_with("-S") || t.starts_with("-R") || t.starts_with("-U")),
        "pip" | "pip3" => matches!(sub.as_deref(), Some("install" | "uninstall")),
        "gem" | "cargo" => matches!(sub.as_deref(), Some("install" | "uninstall")),
        // Bei npm/yarn/pnpm nur GLOBALE Installs (systemweit); lokale sind Routine.
        "npm" | "yarn" | "pnpm" => {
            let is_install = matches!(sub.as_deref(), Some("install" | "add" | "i"));
            let is_global = tokens.iter().any(|t| matches!(t.as_str(), "-g" | "--global"));
            is_install && is_global
        }
        // Datenträger-Eingriffe.
        "dd" | "fdisk" | "parted" | "sgdisk" | "gdisk" | "cfdisk" | "wipefs" | "mkswap" => true,
        // mkfs, mkfs.ext4, mkfs.vfat, ...
        other => other == "mkfs" || other.starts_with("mkfs."),
    }
}

/// Befehle, bei denen Horst einen Satz vor der Ausführung braucht (`reason` beim
/// run_shell-Werkzeug): `sudo`, Installation und Datenträger-Eingriffe aus
/// [command_needs_confirmation] dazu alles, was löscht, verstümmelt, Prozesse beendet oder
/// das System angreift. Für alle anderen Befehle ist der Satz eine freiwillige Zeile in der
/// Oberfläche — die Entscheidung, ob er sein muss, fällt hier und nicht der
/// Pflichtfeld-Trichter in validate.rs, weil der sonst einen inhaltlich richtigen Befehl
/// verwirft. Live am 19.12.2026: Horst steckte Datenmengen von 1 bis 7 KB in das
/// `command`-Argument und ließ dabei regelmäßig das zweite Feld weg.
pub fn begruendung_pflichtig(command: &str) -> bool {
    command_uses_sudo(command)
        || command_needs_confirmation(command)
        || split_shell_segments(command)
            .iter()
            .any(|segment| segment_greift_ein(segment))
}

fn segment_greift_ein(segment: &str) -> bool {
    let tokens = tokenize_shell_words(segment);
    let Some(command_index) = effective_command_index(&tokens) else {
        return false;
    };

    // Verschachtelte Shell-Skripte (bash -c "…") rekursiv prüfen.
    if let Some(skript) = shell_script_argument(&tokens, command_index) {
        if begruendung_pflichtig(skript) {
            return true;
        }
    }

    let base = command_basename(&tokens[command_index]).to_ascii_lowercase();
    match base.as_str() {
        // Löschen und kürzen.
        "rm" | "shred" | "unlink" | "rmdir" | "truncate" => true,
        "find" => tokens.iter().any(|t| t == "-delete"),
        "rsync" => tokens.iter().any(|t| t.starts_with("--delete")),
        // Systemeingriffe und Prozesse.
        "systemctl" | "service" | "loginctl" | "mount" | "umount" | "modprobe" | "kill"
        | "killall" | "pkill" | "reboot" | "poweroff" | "halt" => true,
        // Rechte nur rekursiv — auf einem einzelnen Pfad tut chmod niemandem weh.
        "chmod" | "chown" | "chgrp" => tokens.iter().any(|t| {
            t == "-R" || (t.starts_with('-') && !t.starts_with("--") && t.contains('R'))
        }),
        _ => false,
    }
}

/// Browser-Programme: ihr Start ist die große Ressourcen-Falle auf einem schon vollen
/// Rechner — eine Grafikseite auf der CPU gerendert bläst einen einzelnen Prozess auf
/// mehrere Gigabyte auf.
const BROWSER_PROGRAMME: [&str; 8] = [
    "brave",
    "brave-browser",
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "firefox",
    "microsoft-edge",
];

/// Startet der Befehl einen Browser als Programm? Ein bloßer Suchlauf nach ihm
/// (`pgrep brave`, `pkill -f brave`, `wmctrl -l`) zählt nicht — dort ist der
/// Programmname Argument, nicht das ausgeführte Kommando.
pub fn befehl_startet_browser(command: &str) -> bool {
    for segment in split_shell_segments(command) {
        let tokens = tokenize_shell_words(&segment);
        let Some(index) = effective_command_index(&tokens) else {
            continue;
        };
        let programm = tokens[index]
            .rsplit('/')
            .next()
            .unwrap_or("")
            // `(brave … &)` — die Klammer gehört zum Untershell, nicht zum Programm.
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if BROWSER_PROGRAMME.contains(&programm.as_str()) {
            return true;
        }
    }
    false
}

/// Startet der Befehl einen Browser ohne Obergrenze für den JS-Speicher? Chromium und
/// Abkömmlinge nehmen `--js-flags=--max-old-space-size=<MB>`, Firefox `--max-memory=<MB>`.
/// Ohne Deckel wächst der Heap unbegrenzt — live am 16.12.2026 drei headless Brave mit je
/// bis 4 GB V8, zusammen 62 GiB RAM und Last 6,17.
pub fn browser_ohne_heapdeckel(command: &str) -> bool {
    let klein = command.to_lowercase();
    !(klein.contains("max-old-space-size") || klein.contains("max-memory"))
}

/// Läuft schon ein Browser von der Art, wie Horst ihn zum Testen startet (headless oder
/// mit Wegwerf-Profil)? Aus /proc gelesen, ohne zusätzlichen Prozess.
pub fn browser_test_instanz_laeuft_bereits() -> bool {
    let prozesse = match std::fs::read_dir("/proc") {
        Ok(e) => e,
        Err(_) => return false,
    };
    for eintrag in prozesse {
        let name = match eintrag {
            Ok(e) => e.file_name(),
            Err(_) => continue,
        };
        if !name.to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let pfad = format!("/proc/{}/cmdline", name.to_string_lossy());
        let inhalt = match std::fs::read_to_string(&pfad) {
            Ok(i) => i,
            Err(_) => continue,
        };
        let klein = inhalt.to_lowercase();
        if !BROWSER_PROGRAMME.iter().any(|b| klein.contains(b)) {
            continue;
        }
        if klein.contains("--headless") || klein.contains("--user-data-dir=/tmp") {
            return true;
        }
    }
    false
}
