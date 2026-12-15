use anyhow::Result;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use crate::shell::background::{register_background_task, set_keep_running};

// While a shell command runs, hand the terminal's foreground process group to the
// child so interactive programs (e.g. sudo) can read input and receive Ctrl+C.
// Restores the previous foreground group and signal dispositions on drop, covering
// all return paths.
#[cfg(unix)]
struct TerminalForeground {
    tty_fd: i32,
    prev_pgid: libc::pid_t,
    prev_sigttou: libc::sighandler_t,
    prev_sigint: libc::sighandler_t,
}

#[cfg(unix)]
impl TerminalForeground {
    /// Give the terminal's foreground to `child_pgid` so the child (e.g. sudo)
    /// can read input and receive Ctrl+C. No-op if stdin is not a TTY.
    fn give_to(child_pgid: libc::pid_t) -> Option<Self> {
        let tty_fd = libc::STDIN_FILENO;
        unsafe {
            if libc::isatty(tty_fd) != 1 {
                return None;
            }
            let prev_pgid = libc::tcgetpgrp(tty_fd);
            if prev_pgid < 0 {
                return None;
            }
            // Ignore SIGTTOU so our own tcsetpgrp does not stop us; ignore SIGINT
            // so a stray Ctrl+C during the handover window cannot kill the agent.
            let prev_sigttou = libc::signal(libc::SIGTTOU, libc::SIG_IGN);
            let prev_sigint = libc::signal(libc::SIGINT, libc::SIG_IGN);
            libc::tcsetpgrp(tty_fd, child_pgid);
            Some(Self {
                tty_fd,
                prev_pgid,
                prev_sigttou,
                prev_sigint,
            })
        }
    }
}

#[cfg(unix)]
impl Drop for TerminalForeground {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetpgrp(self.tty_fd, self.prev_pgid);
            libc::signal(libc::SIGTTOU, self.prev_sigttou);
            libc::signal(libc::SIGINT, self.prev_sigint);
        }
    }
}

#[derive(Debug)]
pub struct CommandOutput {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

pub struct ShellManager {
    shell_kind: String,
}

impl ShellManager {
    pub fn new(shell_kind: String) -> Self { Self { shell_kind } }

    pub fn run_command_interruptible(
        &self,
        command: &str,
        cwd: Option<&Path>,
        step_skip: Arc<AtomicBool>,
        task_abort: Arc<AtomicBool>,
        timeout_secs: u64,
    ) -> Result<CommandOutput> {
        let tmp_dir = project_tmp_dir(cwd)?;
        std::fs::create_dir_all(&tmp_dir)?;

        let normalized_command = normalize_project_tmp_paths(command, &tmp_dir);
        let normalized_command = normalize_preferred_commands(&normalized_command);
        let command = normalized_command.as_str();

        if self.shell_kind.as_str() == "bash" && should_detach_background_command(command) {
            return self.run_detached_browser_command(command, cwd);
        }

        let mut cmd = match self.shell_kind.as_str() {
            "powershell" => {
                let mut c = Command::new("powershell");
                c.args(["-NoProfile", "-Command", command]);
                c
            }
            "cmd" => {
                let mut c = Command::new("cmd");
                c.args(["/C", command]);
                c
            }
            _ => {
                let mut c = Command::new("/usr/bin/bash");
                c.arg("-c").arg(command);
                // Keep the current session and controlling terminal so sudo's
                // tty-scoped timestamp remains visible, but isolate the child in
                // its own process group so Ctrl+C/Ctrl+X can still terminate the
                // complete command tree with kill(-pgid, ...).
                #[cfg(unix)]
                c.process_group(0);
                c
            }
        };

        if let Some(dir) = cwd {
            if !dir.exists() {
                return Err(anyhow::anyhow!(
                    "working directory does not exist: {}",
                    dir.display()
                ));
            }
            if !dir.is_dir() {
                return Err(anyhow::anyhow!(
                    "working path is not a directory: {}",
                    dir.display()
                ));
            }
            cmd.current_dir(dir);
        }

        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|error| {
            anyhow::anyhow!(
                "failed to start shell command with shell={} cwd={}: {}",
                self.shell_kind,
                cwd.map(|path| path.display().to_string())
                    .unwrap_or_else(|| "(current)".to_string()),
                error
            )
        })?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("failed to capture shell stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow::anyhow!("failed to capture shell stderr"))?;

        let stdout_reader = std::thread::spawn(move || read_pipe(stdout));
        let stderr_reader = std::thread::spawn(move || read_pipe(stderr));

        let pid = child.id();
        // With process_group(0) the child is its own group leader, so pgid == pid.
        // Give it the terminal foreground so interactive children (sudo) can read
        // input and Ctrl+C reaches them. Dropped on every return path below.
        #[cfg(unix)]
        let _fg = TerminalForeground::give_to(pid as libc::pid_t);
        let started_at = Instant::now();
        let timeout = Duration::from_secs(timeout_secs.max(1));

        loop {
            if task_abort.load(Ordering::SeqCst) {
                terminate_child_process_group(pid, &mut child);
                let _ = child.wait();
                return Ok(collect_command_output(
                    stdout_reader,
                    stderr_reader,
                    143,
                    Some("[Horst] Shell command interrupted by Ctrl+X task abort."),
                ));
            }

            if step_skip.swap(false, Ordering::SeqCst) {
                terminate_child_process_group(pid, &mut child);
                let _ = child.wait();
                return Ok(collect_command_output(
                    stdout_reader,
                    stderr_reader,
                    130,
                    Some("[Horst] Shell command skipped by Ctrl+C."),
                ));
            }

            if started_at.elapsed() >= timeout {
                terminate_child_process_group(pid, &mut child);
                let _ = child.wait();
                let suffix = format!(
                    "[Horst] Shell command timed out after {} seconds.",
                    timeout_secs.max(1)
                );
                return Ok(collect_command_output(
                    stdout_reader,
                    stderr_reader,
                    124,
                    Some(&suffix),
                ));
            }

            if let Some(status) = child.try_wait()? {
                return Ok(collect_command_output(
                    stdout_reader,
                    stderr_reader,
                    status.code().unwrap_or(-1),
                    None,
                ));
            }

            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn run_detached_browser_command(&self, command: &str, cwd: Option<&Path>) -> Result<CommandOutput> {
        let tmp_dir = project_tmp_dir(cwd)?;
        std::fs::create_dir_all(&tmp_dir)?;

        let rewritten_command = rewrite_browser_command(command);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let log_path = tmp_dir.join(format!("horst-bg-{}.log", stamp));

        let wrapped = format!(
            "setsid /usr/bin/bash -lc {} > {} 2>&1 < /dev/null & echo $!",
            shell_single_quote(&rewritten_command),
            shell_single_quote_path(&log_path)
        );

        let mut cmd = Command::new("/usr/bin/bash");
        cmd.arg("-c").arg(&wrapped);

        let cwd_path = if let Some(dir) = cwd {
            if !dir.exists() {
                return Err(anyhow::anyhow!("working directory does not exist: {}", dir.display()));
            }
            if !dir.is_dir() {
                return Err(anyhow::anyhow!("working path is not a directory: {}", dir.display()));
            }
            cmd.current_dir(dir);
            dir.to_path_buf()
        } else {
            arbeits_ordner_fallback()?
        };

        let output = cmd.output().map_err(|e| {
            anyhow::anyhow!(
                "failed to start detached background command with shell={} cwd={}: {}",
                self.shell_kind,
                cwd.map(|p| p.display().to_string()).unwrap_or_else(|| "(current)".to_string()),
                e
            )
        })?;

        let status = output.status.code().unwrap_or(-1);
        let stdout_raw = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        let pid = stdout_raw
            .lines()
            .next()
            .and_then(|line| line.trim().parse::<u32>().ok());

        let mut stdout = String::new();

        if status == 0 {
            if let Some(pid) = pid {
                let kind = background_kind(&rewritten_command);
                let id = register_background_task(
                    rewritten_command.clone(),
                    cwd_path,
                    pid,
                    log_path.clone(),
                    kind.clone(),
                );

                if std::env::var("HORST_BG_KEEP_RUNNING_DEFAULT")
                    .map(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
                    .unwrap_or(false)
                {
                    let _ = set_keep_running(id, true);
                }

                stdout.push_str(&format!(
                    "[Horst] Background Task #{} gestartet: kind={} pid={}\n[Horst] Command: {}\n[Horst] Log: {}\n",
                    id,
                    kind,
                    pid,
                    rewritten_command,
                    log_path.display()
                ));
            } else {
                stdout.push_str(&format!(
                    "[Horst] Background command gestartet, aber PID nicht erkannt.\n[Horst] Command: {}\n[Horst] Log: {}\nRaw stdout:\n{}\n",
                    rewritten_command,
                    log_path.display(),
                    stdout_raw
                ));
            }
        } else {
            stdout.push_str(&stdout_raw);
        }

        Ok(CommandOutput {
            status,
            stdout,
            stderr,
        })
    }
}



fn normalize_preferred_commands(command: &str) -> String {
    let mut out = command.to_string();
    out = replace_standalone_path_token(&out, "python ", "python3 ");
    out = replace_standalone_path_token(&out, "brave ", "brave-browser-stable ");
    out = bound_unbounded_ping_command(&out);

    if should_timeout_foreground_command(&out) {
        // `timeout` exect sein Argument direkt (execvp), OHNE eine Shell dazwischen.
        // Bei einem mehrteiligen Befehl, dessen erster Teil ein Shell-Builtin ist
        // (cd, export, source, ...), schlägt das fehl — "timeout: der Befehl »cd«
        // konnte nicht ausgeführt werden", weil `cd` keine echte Programmdatei ist,
        // die execvp finden kann (live beobachtet 2026-07-10 bei "cd /pfad && ...").
        // Fix: den kompletten Originalbefehl in eine eigene `bash -c` einpacken —
        // timeout exect dann ein echtes Programm (bash), das intern Builtins und
        // Verkettungen (&&, ;, ...) korrekt behandelt.
        out = format!("timeout --preserve-status 15s bash -c {}", shell_quote(&out));
    }

    out
}

/// Einfaches POSIX-Single-Quoting, um einen kompletten Shell-Befehl sicher als EIN
/// Argument (z.B. an `bash -c`) weiterzureichen.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn bound_unbounded_ping_command(command: &str) -> String {
    let trimmed = command.trim_start();

    if !starts_with_command(trimmed, "ping") {
        return command.to_string();
    }

    if command_contains_any(trimmed, &[" -c ", " -w ", " -W ", " --count ", " --deadline "]) {
        return command.to_string();
    }

    if trimmed.contains(" -c") || trimmed.contains("--count") || trimmed.contains("-w") {
        return command.to_string();
    }

    command.replacen("ping ", "ping -c 5 ", 1)
}

fn command_contains_any(command: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| command.contains(needle))
}

fn should_timeout_foreground_command(command: &str) -> bool {
    let trimmed = command.trim_start();
    let normalized = strip_leading_env_assignments(trimmed);

    if normalized.starts_with("timeout ") || normalized.starts_with("setsid ") || normalized.ends_with('&') {
        return false;
    }

    // Generic follow/monitor mode: commands that keep the terminal open.
    let has_follow_mode = command_contains_any(normalized, &[
        " -f ", " --follow", " -F ",
        " --watch", " --monitor", " --continuous",
    ]);

    if has_follow_mode {
        return true;
    }

    // Generic periodic command wrapper. Specific tool name is not the point;
    // the command semantics are: run repeatedly until stopped.
    starts_with_command(normalized, "watch")
}


fn read_pipe<R: Read>(mut pipe: R) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn collect_command_output(
    stdout_reader: std::thread::JoinHandle<std::io::Result<Vec<u8>>>,
    stderr_reader: std::thread::JoinHandle<std::io::Result<Vec<u8>>>,
    status: i32,
    stderr_suffix: Option<&str>,
) -> CommandOutput {
    let stdout_bytes = stdout_reader
        .join()
        .ok()
        .and_then(|result| result.ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_reader
        .join()
        .ok()
        .and_then(|result| result.ok())
        .unwrap_or_default();

    let stdout = String::from_utf8_lossy(&stdout_bytes).to_string();
    let mut stderr = String::from_utf8_lossy(&stderr_bytes).to_string();
    if let Some(suffix) = stderr_suffix {
        if !stderr.is_empty() && !stderr.ends_with('\n') {
            stderr.push('\n');
        }
        stderr.push_str(suffix);
    }

    CommandOutput {
        status,
        stdout,
        stderr,
    }
}

fn terminate_child_process_group(pid: u32, child: &mut std::process::Child) {
    let pgid = format!("-{}", pid);
    let term_status = Command::new("kill")
        .arg("-TERM")
        .arg(&pgid)
        .status();

    if term_status.as_ref().map(|s| !s.success()).unwrap_or(true) {
        let _ = child.kill();
    }

    std::thread::sleep(Duration::from_millis(120));

    // Reap the direct child if TERM already finished it off, so its exit
    // status is collected and its PID cannot be misread as still running.
    let _ = child.try_wait();

    // Whether to send KILL must be decided on the whole PROCESS GROUP, not
    // just the directly spawned `child` (the bash wrapper). A pipeline like
    // `bash -c "python3 app.py | head -50"` runs python3 and head as separate
    // processes in the same group — if bash itself dies quickly from TERM but
    // a GUI toolkit process (GTK/Qt) delays or ignores SIGTERM, `child` alone
    // reports "gone" while the real hold-out keeps Horst's stdout pipe open,
    // so `read_to_end` never sees EOF and the command hangs forever despite
    // the timeout having fired. `kill -0 -pgid` checks whether ANY process in
    // the group still exists. Live-observed 2026-07-11: two separate hangs
    // (SVPManager, a self-built GTK app) traced to exactly this gap.
    let group_alive = Command::new("kill")
        .arg("-0")
        .arg(&pgid)
        .status()
        .map(|status| status.success())
        .unwrap_or(false);

    if group_alive {
        let _ = Command::new("kill")
            .arg("-KILL")
            .arg(&pgid)
            .status();
    }
}

/// Fallback-Ordner, wenn keiner genannt wird: der Workspace derselben Instanz
/// (`HORST_WORKSPACE`, vom Backend beim Start gesetzt) — nicht der Ordner, aus dem der
/// Backend-Prozess einst gestartet wurde. Sonst wandert eine langlebige Shell-Sitzung
/// zwischen zwei Projekten um und legt ihre tmp-Dateien im falschen ab.
fn arbeits_ordner_fallback() -> Result<PathBuf> {
    match std::env::var("HORST_WORKSPACE") {
        Ok(ordner) if !ordner.is_empty() => Ok(PathBuf::from(ordner)),
        _ => std::env::current_dir().map_err(|e| anyhow::anyhow!("kein Arbeitsordner ermittelt: {e}")),
    }
}

fn project_tmp_dir(cwd: Option<&Path>) -> Result<PathBuf> {
    let base = match cwd {
        Some(dir) => dir.to_path_buf(),
        None => arbeits_ordner_fallback()?,
    };
    Ok(base.join("tmp"))
}

fn shell_single_quote_path(path: &Path) -> String {
    shell_single_quote(&path.display().to_string())
}

fn normalize_project_tmp_paths(command: &str, tmp_dir: &Path) -> String {
    // Only rewrite standalone legacy temp paths. Do NOT do blind substring
    // replacement: an absolute workspace path like
    // /home/.../project/tmp/horst-browser.log contains "/tmp/horst-browser.log"
    // as a suffix and would otherwise become project/project/tmp/...
    let tmp = tmp_dir.display().to_string();
    let replacements = [
        ("/tmp/brave_output.txt", format!("{}/brave_output.txt", tmp)),
        ("./tmp/brave_output.txt", format!("{}/brave_output.txt", tmp)),
        ("../tmp/brave_output.txt", format!("{}/brave_output.txt", tmp)),
        ("/tmp/horst-browser.log", format!("{}/horst-browser.log", tmp)),
        ("./tmp/horst-browser.log", format!("{}/horst-browser.log", tmp)),
        ("../tmp/horst-browser.log", format!("{}/horst-browser.log", tmp)),
        ("/tmp/horst-brave.log", format!("{}/horst-brave.log", tmp)),
        ("./tmp/horst-brave.log", format!("{}/horst-brave.log", tmp)),
        ("../tmp/horst-brave.log", format!("{}/horst-brave.log", tmp)),
    ];

    let mut out = command.to_string();
    for (from, to) in replacements {
        out = replace_standalone_path_token(&out, from, &to);
    }
    out
}

fn replace_standalone_path_token(input: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while let Some(rel) = input[i..].find(from) {
        let start = i + rel;
        let end = start + from.len();

        let before_ok = start == 0 || is_shell_token_boundary(input.as_bytes()[start - 1] as char);
        let after_ok = end == input.len() || is_shell_token_boundary(input.as_bytes()[end] as char);

        if before_ok && after_ok {
            out.push_str(&input[i..start]);
            out.push_str(to);
            i = end;
        } else {
            out.push_str(&input[i..end]);
            i = end;
        }
    }

    out.push_str(&input[i..]);
    out
}

fn is_shell_token_boundary(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '\'' | '"' | '`' | '|' | '&' | ';' | '<' | '>' | '(' | ')' )
}

fn rewrite_browser_command(command: &str) -> String {
    let trimmed = command.trim();
    let Some((prefix, executable, suffix)) = split_first_command_token(trimmed) else {
        return trimmed.to_string();
    };

    let replacement = match executable {
        "brave" => first_available_command(&["brave-browser-stable", "brave-browser"]),
        "brave-browser" => first_available_command(&["brave-browser-stable", "brave-browser"]),
        "chromium" => first_available_command(&["chromium", "chromium-browser"]),
        "chromium-browser" => first_available_command(&["chromium-browser", "chromium"]),
        "chrome" => first_available_command(&["chrome", "google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "brave-browser-stable", "brave-browser"]),
        "google-chrome" => first_available_command(&["google-chrome", "google-chrome-stable", "chrome"]),
        "google-chrome-stable" => first_available_command(&["google-chrome-stable", "google-chrome", "chrome"]),
        _ => Some(executable.to_string()),
    }
    .unwrap_or_else(|| executable.to_string());

    format!("{}{}{}", prefix, replacement, suffix)
}

fn split_first_command_token(command: &str) -> Option<(String, &str, String)> {
    let mut offset = 0usize;
    let bytes = command.as_bytes();

    while offset < command.len() {
        while offset < command.len() && bytes[offset].is_ascii_whitespace() {
            offset += 1;
        }

        let rest = &command[offset..];
        let token_len = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let token = &rest[..token_len];

        if token.is_empty() {
            return None;
        }

        if token.contains('=') && !token.starts_with('-') {
            offset += token_len;
            continue;
        }

        let prefix = command[..offset].to_string();
        let suffix = command[offset + token_len..].to_string();
        return Some((prefix, token, suffix));
    }

    None
}

fn first_available_command(names: &[&str]) -> Option<String> {
    for name in names {
        if Command::new("/usr/bin/env")
            .arg("sh")
            .arg("-c")
            .arg(format!("command -v {} >/dev/null 2>&1", shell_single_quote(name)))
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
        {
            return Some((*name).to_string());
        }
    }

    None
}

fn should_detach_background_command(command: &str) -> bool {
    let trimmed = command.trim_start();
    let normalized = strip_leading_env_assignments(trimmed);

    // A long-running HTTP server ANYWHERE in the command (not only as the first
    // token, e.g. `cd dir && python3 -m http.server 8765 &`) must be detached.
    // Otherwise it inherits the captured stdout/stderr pipes and the reader
    // threads never see EOF, so the command hangs after it has logically ended.
    if normalized.contains("-m http.server") {
        return true;
    }

    // Any backgrounding `&` leaves a process running past the command's own exit,
    // which would keep the capture pipes open → detach instead.
    if has_background_ampersand(normalized) {
        return true;
    }

    starts_with_command(normalized, "brave-browser-stable")
        || starts_with_command(normalized, "brave-browser")
        || starts_with_command(normalized, "brave")
        || starts_with_command(normalized, "chromium")
        || starts_with_command(normalized, "chromium-browser")
        || starts_with_command(normalized, "google-chrome")
        || starts_with_command(normalized, "google-chrome-stable")
        || starts_with_command(normalized, "chrome")
        || starts_with_command(normalized, "firefox")
        || starts_with_command(normalized, "firefox-esr")
        || starts_with_command(normalized, "xdg-open")
        || starts_with_command(normalized, "gtk-launch")
        || starts_with_command(normalized, "gio open")
        || starts_with_command(normalized, "flatpak run")
        || starts_with_command(normalized, "flatpak-spawn")
}

// True if the command contains a backgrounding `&` operator: an ampersand that
// terminates a command (followed only by spaces/tabs before a newline, `;`, or the
// end of the string). Excludes `&&` (logical AND) and `&>` / `>&` redirections, and
// a quoted literal `&` followed by more text on the same line.
// `pub(crate)`: das Shell-Werkzeug braucht dieselbe Prüfung, um einen FLUX-Lauf zu erkennen,
// den das Modell mit `&` in den Hintergrund schieben will — zwei verschiedene Ampersand-
// Auslegungen im selben Programm wären ein Programmierfehler.
pub(crate) fn has_background_ampersand(command: &str) -> bool {
    let bytes = command.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'&' {
            continue;
        }
        let prev = i.checked_sub(1).map(|j| bytes[j]);
        if prev == Some(b'&') || prev == Some(b'>') {
            continue;
        }
        match bytes.get(i + 1).copied() {
            Some(b'&') | Some(b'>') => continue,
            _ => {}
        }
        let mut j = i + 1;
        while matches!(bytes.get(j).copied(), Some(b' ') | Some(b'\t')) {
            j += 1;
        }
        match bytes.get(j).copied() {
            None | Some(b'\n') | Some(b'\r') | Some(b';') => return true,
            _ => continue,
        }
    }
    false
}

fn background_kind(command: &str) -> String {
    let normalized = strip_leading_env_assignments(command.trim_start());

    if normalized.contains("-m http.server") {
        "server".to_string()
    } else if starts_with_command(normalized, "brave-browser-stable")
        || starts_with_command(normalized, "brave-browser")
        || starts_with_command(normalized, "brave")
        || starts_with_command(normalized, "chromium")
        || starts_with_command(normalized, "chromium-browser")
        || starts_with_command(normalized, "google-chrome")
        || starts_with_command(normalized, "google-chrome-stable")
        || starts_with_command(normalized, "chrome")
    {
        "browser".to_string()
    } else if starts_with_command(normalized, "flatpak run")
        || starts_with_command(normalized, "flatpak-spawn")
        || starts_with_command(normalized, "xdg-open")
        || starts_with_command(normalized, "gtk-launch")
        || starts_with_command(normalized, "gio open")
    {
        "gui".to_string()
    } else {
        "background".to_string()
    }
}

fn strip_leading_env_assignments(mut command: &str) -> &str {
    loop {
        let Some(space_index) = command.find(char::is_whitespace) else {
            return command;
        };

        let first = &command[..space_index];
        let rest = &command[space_index..];

        if first.contains('=') && !first.starts_with('-') {
            command = rest.trim_start();
        } else {
            return command;
        }
    }
}

fn starts_with_command(command: &str, executable: &str) -> bool {
    let command = command.trim_start();
    let executable = executable.trim();

    if command == executable {
        return true;
    }

    let Some(rest) = command.strip_prefix(executable) else {
        return false;
    };

    rest.chars().next().map(|c| c.is_whitespace()).unwrap_or(false)
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
