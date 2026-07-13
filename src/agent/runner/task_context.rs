//! Bündelt die geteilten Handles, die ein Task-Start braucht — ein einzelner
//! Parameter statt einer wachsenden Liste einzelner Arc-Parameter bei
//! `start_chat_task`/`Runner::new`. Wird EINMAL pro Server-Instanz gebaut (in
//! `ipc.rs::handle_connection`) und sowohl an den WebSocket- als auch den
//! D-Bus-Pfad (`dbus_service::register`) weitergereicht — dadurch teilen sich
//! beide Wege dieselbe `PendingInputMap`, ohne dass eine der beiden Stellen sie
//! separat verdrahten muss.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

use super::{
    ApprovalMap, ConversationLog, MemoryStore, PasswordMap, PendingInputMap, QuestionMap,
    SudoPassword, TaskAbortMap,
};

#[derive(Clone)]
pub struct TaskContext {
    pub approvals: ApprovalMap,
    pub conv: ConversationLog,
    pub memory: MemoryStore,
    pub passwords: PasswordMap,
    pub sudo_password: SudoPassword,
    pub questions: QuestionMap,
    pub running_tasks: Arc<Mutex<HashMap<String, JoinHandle<()>>>>,
    pub task_abort_flags: TaskAbortMap,
    pub pending_input: PendingInputMap,
}

impl TaskContext {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        approvals: ApprovalMap,
        conv: ConversationLog,
        memory: MemoryStore,
        passwords: PasswordMap,
        sudo_password: SudoPassword,
        questions: QuestionMap,
        running_tasks: Arc<Mutex<HashMap<String, JoinHandle<()>>>>,
        task_abort_flags: TaskAbortMap,
        pending_input: PendingInputMap,
    ) -> Self {
        Self {
            approvals,
            conv,
            memory,
            passwords,
            sudo_password,
            questions,
            running_tasks,
            task_abort_flags,
            pending_input,
        }
    }
}
