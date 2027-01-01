//! Headless `Process` model: spawns a child with a controlled environment,
//! captures stdout/stderr incrementally and tracks running state and exit
//! code. No Qt event loop is needed; callers poll [`Process::poll_state`] or
//! block on [`Process::wait`].

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Configuration of a [`Process`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessConfig {
    pub command: Vec<String>,
    pub working_directory: Option<String>,
    /// Environment variables applied on top of the inherited environment, or
    /// the only environment when `clear_environment` is true.
    pub environment: BTreeMap<String, String>,
    pub clear_environment: bool,
    pub stdin_enabled: bool,
}

/// Lifecycle/event log entry of a process run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessEvent {
    Started { pid: u32 },
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    Exited { code: i32, crashed: bool },
}

/// Error returned when a process cannot be spawned or is already running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessError {
    EmptyCommand,
    AlreadyRunning,
    SpawnFailed(String),
}

impl std::fmt::Display for ProcessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProcessError::EmptyCommand => f.write_str("empty command"),
            ProcessError::AlreadyRunning => f.write_str("process is already running"),
            ProcessError::SpawnFailed(message) => write!(f, "spawn failed: {message}"),
        }
    }
}

impl std::error::Error for ProcessError {}

/// Public snapshot of a process run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessState {
    pub running: bool,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub crashed: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

struct OutputShared {
    stdout: Arc<Mutex<Vec<u8>>>,
    stderr: Arc<Mutex<Vec<u8>>>,
}

/// Headless process controller.
pub struct Process {
    config: ProcessConfig,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    readers: Option<(JoinHandle<()>, JoinHandle<()>)>,
    shared: Option<OutputShared>,
    running: bool,
    pid: Option<u32>,
    exit_code: Option<i32>,
    crashed: bool,
    stdout_cursor: usize,
    stderr_cursor: usize,
    events: Vec<ProcessEvent>,
    error: Option<String>,
}

impl Default for Process {
    fn default() -> Self {
        Self::new()
    }
}

impl Process {
    pub fn new() -> Self {
        Self {
            config: ProcessConfig::default(),
            child: None,
            stdin: None,
            readers: None,
            shared: None,
            running: false,
            pid: None,
            exit_code: None,
            crashed: false,
            stdout_cursor: 0,
            stderr_cursor: 0,
            events: Vec::new(),
            error: None,
        }
    }

    pub fn with_config(config: ProcessConfig) -> Self {
        let mut process = Self::new();
        process.config = config;
        process
    }

    pub fn config(&self) -> &ProcessConfig {
        &self.config
    }

    pub fn set_command(&mut self, command: Vec<String>) -> bool {
        if self.config.command == command {
            return false;
        }
        self.config.command = command;
        true
    }

    pub fn set_working_directory(&mut self, dir: Option<String>) {
        self.config.working_directory = dir;
    }

    pub fn set_environment(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.config.environment.insert(key.into(), value.into());
    }

    pub fn set_clear_environment(&mut self, clear: bool) {
        self.config.clear_environment = clear;
    }

    pub fn set_stdin_enabled(&mut self, enabled: bool) {
        self.config.stdin_enabled = enabled;
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    pub fn crashed(&self) -> bool {
        self.crashed
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn stdout(&self) -> Vec<u8> {
        self.shared
            .as_ref()
            .map(|s| s.stdout.lock().map(|g| g.clone()).unwrap_or_default())
            .unwrap_or_default()
    }

    pub fn stderr(&self) -> Vec<u8> {
        self.shared
            .as_ref()
            .map(|s| s.stderr.lock().map(|g| g.clone()).unwrap_or_default())
            .unwrap_or_default()
    }

    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout()).into_owned()
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr()).into_owned()
    }

    pub fn drain_events(&mut self) -> Vec<ProcessEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn state(&mut self) -> ProcessState {
        self.poll_state();
        ProcessState {
            running: self.running,
            pid: self.pid,
            exit_code: self.exit_code,
            crashed: self.crashed,
            stdout: self.stdout(),
            stderr: self.stderr(),
        }
    }

    /// Spawns the configured command. Returns an error if the command is
    /// empty, already running or cannot be spawned.
    pub fn start(&mut self) -> Result<(), ProcessError> {
        if self.running {
            return Err(ProcessError::AlreadyRunning);
        }
        let Some(program) = self.config.command.first() else {
            return Err(ProcessError::EmptyCommand);
        };
        let mut command = Command::new(program);
        command.args(&self.config.command[1..]);
        if self.config.clear_environment {
            command.env_clear();
        }
        for (key, value) in &self.config.environment {
            command.env(key, value);
        }
        if let Some(dir) = &self.config.working_directory {
            if dir.is_empty() {
                return Err(ProcessError::SpawnFailed("empty working directory".into()));
            }
            command.current_dir(PathBuf::from(dir));
        }
        // Keep the child (and any helpers it spawns) in its own process group
        // so termination also reaps descendants that keep stdout pipes open.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        command.stdin(if self.config.stdin_enabled {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        command.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                let message = err.to_string();
                self.error = Some(message.clone());
                self.events.push(ProcessEvent::Exited { code: -1, crashed: true });
                return Err(ProcessError::SpawnFailed(message));
            }
        };
        self.error = None;
        self.pid = Some(child.id());
        self.exit_code = None;
        self.crashed = false;
        self.running = true;
        self.stdout_cursor = 0;
        self.stderr_cursor = 0;
        let stdout = Arc::new(Mutex::new(Vec::new()));
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let stdin = child.stdin.take();
        let stdout_reader = child.stdout.take();
        let stderr_reader = child.stderr.take();
        let out_handle = spawn_reader(stdout_reader, stdout.clone());
        let err_handle = spawn_reader(stderr_reader, stderr.clone());
        self.stdin = stdin;
        self.shared = Some(OutputShared { stdout, stderr });
        self.readers = Some((out_handle, err_handle));
        self.child = Some(child);
        self.events.push(ProcessEvent::Started { pid: self.pid.unwrap_or(0) });
        Ok(())
    }

    /// Writes bytes to the child's stdin pipe. Returns false when stdin is not
    /// piped (see [`ProcessConfig::stdin_enabled`]) or the write fails.
    pub fn write_stdin(&mut self, data: &[u8]) -> bool {
        if !self.running {
            return false;
        }
        let Some(stdin) = self.stdin.as_mut() else {
            return false;
        };
        stdin.write_all(data).is_ok() && stdin.flush().is_ok()
    }

    /// Closes the child's stdin pipe, if one is open.
    pub fn close_stdin(&mut self) {
        self.stdin.take();
    }

    /// Sends an arbitrary POSIX signal number to a running child.
    pub fn send_signal(&mut self, signal: i32) -> bool {
        let Some(pid) = self.pid else {
            return false;
        };
        if !self.running {
            return false;
        }
        #[cfg(unix)]
        {
            // Safety: signal the process group / child pid we spawned.
            unsafe extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            let group_result = unsafe { kill(-(pid as i32), signal) };
            if group_result != 0 {
                unsafe { kill(pid as i32, signal) == 0 }
            } else {
                true
            }
        }
        #[cfg(not(unix))]
        {
            let _ = signal;
            self.child.as_mut().map(|child| child.kill().is_ok()).unwrap_or(false)
        }
    }

    /// Terminates a running child, giving it a short grace period after
    /// SIGTERM before escalating to SIGKILL and reaping it.
    pub fn terminate(&mut self) {
        if !self.running {
            return;
        }
        self.close_stdin();
        self.send_signal(15);
        let deadline = Instant::now() + Duration::from_millis(100);
        loop {
            let status = match self.child.as_mut() {
                Some(child) => match child.try_wait() {
                    Ok(status) => status,
                    Err(_) => break,
                },
                None => {
                    self.finish(None);
                    return;
                }
            };
            if let Some(status) = status {
                self.finish(Some(status));
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.send_signal(9);
        if let Some(mut child) = self.child.take() {
            let status = child.wait().ok();
            self.finish(status);
        }
    }

    /// Drains new output into the event log. Returns whether any new output was
    /// observed.
    fn flush_output(&mut self) -> bool {
        let Some(shared) = &self.shared else {
            return false;
        };
        // Only copy bytes produced since the previous poll. Cloning the whole
        // accumulated buffer on every poll is O(n^2) for long-running helpers
        // that stream output (workspace watchers, spectrum feed, ...).
        let out_chunk = shared
            .stdout
            .lock()
            .ok()
            .map(|buf| {
                if buf.len() > self.stdout_cursor {
                    Some(buf[self.stdout_cursor..].to_vec())
                } else {
                    None
                }
            })
            .unwrap_or(None);
        let err_chunk = shared
            .stderr
            .lock()
            .ok()
            .map(|buf| {
                if buf.len() > self.stderr_cursor {
                    Some(buf[self.stderr_cursor..].to_vec())
                } else {
                    None
                }
            })
            .unwrap_or(None);
        let mut emitted = false;
        if let Some(chunk) = out_chunk {
            self.stdout_cursor += chunk.len();
            self.events.push(ProcessEvent::Stdout(chunk));
            emitted = true;
        }
        if let Some(chunk) = err_chunk {
            self.stderr_cursor += chunk.len();
            self.events.push(ProcessEvent::Stderr(chunk));
            emitted = true;
        }
        emitted
    }

    /// Non-blocking poll: reaps the child if it exited, joins readers and logs
    /// the exit event. Returns true while the process is still running.
    pub fn poll_state(&mut self) -> bool {
        if !self.running {
            self.flush_output();
            return false;
        }
        self.flush_output();
        let status = match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(status) => status,
                Err(_) => None,
            },
            None => None,
        };
        if let Some(status) = status {
            self.finish(Some(status));
        }
        self.running
    }

    /// Blocks until the child exits, then joins readers and flushes output.
    /// Returns the exit code (`-1` if killed by a signal or not started).
    pub fn wait(&mut self) -> i32 {
        if let Some(mut child) = self.child.take() {
            let status = child.wait().ok();
            self.finish(status);
        } else {
            self.flush_output();
        }
        self.exit_code.unwrap_or(-1)
    }

    fn finish(&mut self, status: Option<std::process::ExitStatus>) {
        if let Some((out_reader, err_reader)) = self.readers.take() {
            let _ = out_reader.join();
            let _ = err_reader.join();
        }
        let (code, crashed) = match status {
            Some(status) => (status.code().unwrap_or(-1), status.code().is_none()),
            None => (-1, true),
        };
        self.stdin.take();
        self.exit_code = Some(code);
        self.crashed = crashed;
        self.running = false;
        self.child = None;
        self.flush_output();
        self.events.push(ProcessEvent::Exited { code, crashed });
    }

    /// Sends SIGTERM to a running child (no-op when stopped). On Unix only;
    /// the model is not expected to run on non-Unix platforms.
    pub fn signal_term(&mut self) -> bool {
        self.send_signal(15)
    }

    /// Restarts the command if it was running, or starts it otherwise.
    pub fn restart(&mut self) -> Result<(), ProcessError> {
        let was_running = self.running;
        if was_running {
            self.signal_term();
            self.wait();
        }
        self.start()
    }
}

fn spawn_reader<R: Read + Send + 'static>(
    reader: Option<R>,
    target: Arc<Mutex<Vec<u8>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let Some(mut reader) = reader else {
            return;
        };
        let mut buffer = [0u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    if let Ok(mut guard) = target.lock() {
                        guard.extend_from_slice(&buffer[..read]);
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    })
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.running {
            self.terminate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_stdout_stderr_and_exit_code() {
        let mut process = Process::new();
        process.set_command(vec![
            "sh".into(),
            "-c".into(),
            "printf 'hello out'; printf 'bad err' >&2; exit 3".into(),
        ]);
        process.start().unwrap();
        assert!(process.pid().is_some());
        assert_eq!(process.wait(), 3);
        assert!(!process.running());
        assert_eq!(process.stdout_text(), "hello out");
        assert_eq!(process.stderr_text(), "bad err");
        assert_eq!(process.exit_code(), Some(3));
        assert!(!process.crashed());
        let events = process.drain_events();
        assert!(matches!(events.first(), Some(ProcessEvent::Started { .. })));
        assert!(events.iter().any(|e| matches!(e, ProcessEvent::Stdout(b) if b == b"hello out")));
        assert!(events.iter().any(|e| matches!(e, ProcessEvent::Stderr(b) if b == b"bad err")));
        assert!(events.iter().any(|e| matches!(e, ProcessEvent::Exited { code: 3, crashed: false })));
    }

    #[test]
    fn controlled_environment_and_working_directory() {
        let mut process = Process::new();
        process.set_command(vec![
            "sh".into(),
            "-c".into(),
            "printf '%s|%s|%s' \"$KANI_TEST_VAR\" \"${PATH:-unset}\" \"$(pwd)\"".into(),
        ]);
        process.set_clear_environment(true);
        process.set_environment("KANI_TEST_VAR", "kani-value");
        process.set_environment("PATH", "/bin:/usr/bin");
        process.set_working_directory(Some("/".into()));
        process.start().unwrap();
        process.wait();
        assert_eq!(process.stdout_text(), "kani-value|/bin:/usr/bin|/");
    }

    #[test]
    fn spawn_failure_records_error_and_events() {
        let mut process = Process::new();
        assert_eq!(process.start(), Err(ProcessError::EmptyCommand));
        process.set_command(vec!["/nonexistent/kani-binary-xyz".into()]);
        assert!(matches!(process.start(), Err(ProcessError::SpawnFailed(_))));
        assert!(process.error().is_some());
        assert!(!process.running());
        let events = process.drain_events();
        assert!(events.iter().any(|e| matches!(e, ProcessEvent::Exited { crashed: true, .. })));
    }

    #[test]
    fn running_state_and_duplicate_start_are_tracked() {
        let mut process = Process::new();
        process.set_command(vec!["sh".into(), "-c".into(), "printf x".into()]);
        process.start().unwrap();
        // The process may finish quickly; starting again while alive is refused.
        if process.running() {
            assert_eq!(process.start(), Err(ProcessError::AlreadyRunning));
        }
        process.wait();
        assert_eq!(process.stdout_text(), "x");
        assert!(!process.running());
    }

    #[test]
    fn restart_reuses_configuration() {
        let mut process = Process::new();
        process.set_command(vec!["sh".into(), "-c".into(), "printf run".into()]);
        process.start().unwrap();
        assert_eq!(process.wait(), 0);
        process.restart().unwrap();
        assert_eq!(process.wait(), 0);
        assert_eq!(process.stdout_text(), "run");
    }

    #[test]
    fn signal_terminates_running_child() {
        let mut process = Process::new();
        process.set_command(vec!["sh".into(), "-c".into(), "sleep 5".into()]);
        process.start().unwrap();
        assert!(process.signal_term());
        let code = process.wait();
        assert_ne!(code, 0);
        assert!(!process.running());
    }
}
