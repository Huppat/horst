use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct BackgroundTask {
    pub id: usize,
    pub pid: u32,
    pub command: String,
    pub cwd: PathBuf,
    pub log_path: PathBuf,
    pub started_at_epoch_secs: u64,
    pub status: BackgroundTaskStatus,
    pub kind: String,
    pub keep_running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundTaskStatus {
    Running,
    Stopped,
    Unknown,
}

static BACKGROUND_TASKS: OnceLock<Mutex<Vec<BackgroundTask>>> = OnceLock::new();

fn tasks() -> &'static Mutex<Vec<BackgroundTask>> {
    BACKGROUND_TASKS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn register_background_task(
    command: String,
    cwd: PathBuf,
    pid: u32,
    log_path: PathBuf,
    kind: String,
) -> usize {
    let mut guard = tasks().lock().expect("background task registry poisoned");
    let id = guard.len() + 1;
    let started_at_epoch_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let keep_running = std::env::var("HORST_BG_KEEP_RUNNING_DEFAULT")
        .map(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false);

    guard.push(BackgroundTask {
        id,
        pid,
        command,
        cwd,
        log_path,
        started_at_epoch_secs,
        status: BackgroundTaskStatus::Running,
        kind,
        keep_running,
    });

    id
}

fn refresh_background_task_statuses_locked(tasks: &mut [BackgroundTask]) {
    for task in tasks.iter_mut() {
        if task.status != BackgroundTaskStatus::Running {
            continue;
        }

        let status = Command::new("kill")
            .arg("-0")
            .arg(task.pid.to_string())
            .status();

        match status {
            Ok(exit) if exit.success() => task.status = BackgroundTaskStatus::Running,
            Ok(_) => task.status = BackgroundTaskStatus::Stopped,
            Err(_) => task.status = BackgroundTaskStatus::Unknown,
        }
    }
}

pub fn background_task_snapshot() -> Vec<BackgroundTask> {
    let mut guard = match tasks().lock() {
        Ok(guard) => guard,
        Err(_) => return Vec::new(),
    };

    refresh_background_task_statuses_locked(&mut guard);
    guard.clone()
}

pub fn set_keep_running(id: usize, keep_running: bool) -> bool {
    let mut guard = match tasks().lock() {
        Ok(guard) => guard,
        Err(_) => return false,
    };

    if let Some(task) = guard.iter_mut().find(|task| task.id == id) {
        task.keep_running = keep_running;
        true
    } else {
        false
    }
}

pub fn stop_background_task(id: usize) -> bool {
    let mut guard = match tasks().lock() {
        Ok(guard) => guard,
        Err(_) => return false,
    };

    let Some(task) = guard.iter_mut().find(|task| task.id == id) else {
        return false;
    };

    if task.status != BackgroundTaskStatus::Running && task.status != BackgroundTaskStatus::Unknown {
        return true;
    }

    // Verify the stored PID is still alive before sending group signals.
    // A stored PID may have been recycled by the OS after the task exited;
    // sending kill(-pid, …) to a recycled PID hits an unrelated process group.
    let alive = Command::new("kill")
        .arg("-0")
        .arg(task.pid.to_string())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    if !alive {
        task.status = BackgroundTaskStatus::Stopped;
        return true;
    }

    let pgid = format!("-{}", task.pid);
    let group_status = Command::new("kill")
        .arg("-TERM")
        .arg(&pgid)
        .status();

    if group_status.as_ref().map(|s| !s.success()).unwrap_or(true) {
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(task.pid.to_string())
            .status();
    }

    task.status = BackgroundTaskStatus::Stopped;
    true
}

pub fn cleanup_background_tasks() {
    let snapshot = background_task_snapshot();

    for task in snapshot {
        if task.keep_running || (task.status != BackgroundTaskStatus::Running && task.status != BackgroundTaskStatus::Unknown) {
            continue;
        }

        eprintln!(
            "[Sancho] Background Task #{} wird beendet: kind={} pid={} age={}s cwd={} log={} command={}",
            task.id,
            task.kind,
            task.pid,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
                .saturating_sub(task.started_at_epoch_secs),
            task.cwd.display(),
            task.log_path.display(),
            task.command
        );

        let _ = stop_background_task(task.id);
    }
}

pub struct BackgroundCleanupGuard;

impl BackgroundCleanupGuard {
    pub fn new() -> Self {
        Self
    }
}

impl Drop for BackgroundCleanupGuard {
    fn drop(&mut self) {
        cleanup_background_tasks();
    }
}
