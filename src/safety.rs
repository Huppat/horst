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

    // Desktop session quit commands
    if matches!(
        base,
        "gnome-session-quit"
            | "cinnamon-session-quit"
            | "cinnamon-session-binary"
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

    // loginctl terminate-*/kill-*
    if base == "loginctl" {
        if let Some(subcmd) = tokens.get(command_index + 1) {
            if matches!(
                subcmd.as_str(),
                "terminate-session" | "kill-session" | "terminate-user" | "kill-user"
            ) {
                return true;
            }
        }
    }

    // systemctl poweroff/reboot/halt/suspend, and
    // systemctl --user stop graphical-session.target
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
        if non_flags.contains(&"stop")
            && args.iter().any(|t| t.contains("graphical-session"))
        {
            return true;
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

    false
}

/// True if the command could terminate the user's login session or the whole
/// system — e.g. `shutdown`, `loginctl terminate-session`, `pkill -u hubi`,
/// `kill -9 -1`, `gnome-session-quit`. Hard-blocked; no override.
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

#[cfg(test)]
mod tests {
    use super::{command_needs_confirmation, command_uses_sudo, is_forbidden_root_delete};

    #[test]
    fn confirmation_for_installs_and_disk_ops() {
        assert!(command_needs_confirmation("sudo apt install vlc"));
        assert!(command_needs_confirmation("apt-get remove firefox"));
        assert!(command_needs_confirmation("flatpak install flathub org.blender.Blender"));
        assert!(command_needs_confirmation("pip3 install requests"));
        assert!(command_needs_confirmation("npm install -g typescript"));
        assert!(command_needs_confirmation("sudo dd if=a.img of=/dev/sdb"));
        assert!(command_needs_confirmation("sudo mkfs.ext4 /dev/sdb1"));
    }

    #[test]
    fn no_confirmation_for_harmless_commands() {
        assert!(!command_needs_confirmation("pwd"));
        assert!(!command_needs_confirmation("ls -la"));
        assert!(!command_needs_confirmation("apt list --installed"));
        assert!(!command_needs_confirmation("apt search vlc"));
        assert!(!command_needs_confirmation("npm install")); // lokal, kein -g
        assert!(!command_needs_confirmation("cat /etc/os-release"));
    }

    #[test]
    fn blocks_only_recursive_root_deletion() {
        assert!(is_forbidden_root_delete("rm -rf /"));
        assert!(is_forbidden_root_delete("sudo -n /bin/rm -fr /*"));
        assert!(is_forbidden_root_delete("rm --recursive --force -- /"));
        assert!(is_forbidden_root_delete("bash -c 'rm -rf /'"));
        assert!(is_forbidden_root_delete("env FOO=1 rm -r /home/.."));

        assert!(!is_forbidden_root_delete("rm -rf /tmp/test"));
        assert!(!is_forbidden_root_delete("rm file.txt"));
        assert!(!is_forbidden_root_delete("echo 'rm -rf /'"));
    }

    #[test]
    fn detects_sudo_without_treating_plain_text_as_a_command() {
        assert!(command_uses_sudo("sudo apt update"));
        assert!(command_uses_sudo("bash -c 'sudo systemctl restart ssh'"));
        assert!(!command_uses_sudo("echo 'sudo apt update'"));
    }

    #[test]
    fn blocks_session_and_shutdown_commands() {
        use super::is_forbidden_session_killer;

        // System shutdown variants
        assert!(is_forbidden_session_killer("shutdown now"));
        assert!(is_forbidden_session_killer("shutdown -h now"));
        assert!(is_forbidden_session_killer("sudo poweroff"));
        assert!(is_forbidden_session_killer("reboot"));
        assert!(is_forbidden_session_killer("bash -c 'reboot'"));
        assert!(is_forbidden_session_killer("systemctl poweroff"));
        assert!(is_forbidden_session_killer("systemctl reboot"));
        assert!(is_forbidden_session_killer("sudo systemctl halt"));

        // Session manager commands
        assert!(is_forbidden_session_killer("gnome-session-quit --logout"));
        assert!(is_forbidden_session_killer("xfce4-session-logout"));
        assert!(is_forbidden_session_killer("dm-tool switch-to-greeter"));

        // loginctl
        assert!(is_forbidden_session_killer("loginctl terminate-session $XDG_SESSION_ID"));
        assert!(is_forbidden_session_killer("loginctl kill-session 3"));
        assert!(is_forbidden_session_killer("loginctl terminate-user hubi"));
        assert!(is_forbidden_session_killer("sudo loginctl kill-user 1000"));

        // kill / pkill / killall targeting all user processes
        assert!(is_forbidden_session_killer("kill -9 -1"));
        assert!(is_forbidden_session_killer("kill -KILL -1"));
        assert!(is_forbidden_session_killer("pkill -u hubi"));
        assert!(is_forbidden_session_killer("pkill -U 1000"));
        assert!(is_forbidden_session_killer("killall -u hubi"));
        assert!(is_forbidden_session_killer("sudo pkill -u $USER"));

        // graphical-session via systemctl
        assert!(is_forbidden_session_killer(
            "systemctl --user stop graphical-session.target"
        ));

        // Cinnamon (Linux Mint) — previously missing
        assert!(is_forbidden_session_killer("cinnamon-session-quit --reboot"));
        assert!(is_forbidden_session_killer("cinnamon-session-quit --logout"));
        assert!(is_forbidden_session_killer("sudo cinnamon-session-quit --logout --no-prompt"));

        // Other desktop environments
        assert!(is_forbidden_session_killer("lxde-logout"));
        assert!(is_forbidden_session_killer("lxqt-leave"));
        assert!(is_forbidden_session_killer("mate-session-save --logout"));

        // Allowed: status queries, killing specific processes, plain text
        assert!(!is_forbidden_session_killer("systemctl status"));
        assert!(!is_forbidden_session_killer("systemctl --user status"));
        assert!(!is_forbidden_session_killer("pkill firefox"));
        assert!(!is_forbidden_session_killer("kill 12345"));
        assert!(!is_forbidden_session_killer("kill -9 12345"));
        assert!(!is_forbidden_session_killer("echo 'shutdown now'"));
        assert!(!is_forbidden_session_killer("loginctl list-sessions"));
    }

    #[test]
    fn blocks_killing_llama_server_or_port_8080() {
        use super::is_forbidden_llama_kill;

        assert!(is_forbidden_llama_kill("kill $(lsof -t -i:8080)"));
        assert!(is_forbidden_llama_kill(
            "kill $(lsof -t -i:8080) 2>/dev/null; sleep 1; python3 -m http.server 8080 &"
        ));
        assert!(is_forbidden_llama_kill("fuser -k 8080/tcp"));
        assert!(is_forbidden_llama_kill("lsof -t -i:8080 | xargs kill"));
        assert!(is_forbidden_llama_kill("pkill -f llama-server"));
        assert!(is_forbidden_llama_kill("sudo kill $(lsof -t -i:8080)"));
        assert!(is_forbidden_llama_kill("bash -c 'fuser -k 8080/tcp'"));

        // Allowed: talking to / listing the port, or plain text.
        assert!(!is_forbidden_llama_kill("curl -s localhost:8080/health"));
        assert!(!is_forbidden_llama_kill("lsof -i:8080"));
        assert!(!is_forbidden_llama_kill("echo \"kill 8080\""));
        assert!(!is_forbidden_llama_kill("python3 -m http.server 8888 &"));
    }
}
