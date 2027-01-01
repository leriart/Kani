//! Greetd IPC client/state machine (re-export of `kani-shell`'s shared
//! implementation) plus a small convenience connection helper.

pub use kani_shell::services::greetd::*;

/// Connect to a greetd Unix socket and return a state machine session.
pub fn connect(path: impl AsRef<std::path::Path>) -> Result<GreetdSession, String> {
    GreetdSession::connect(path)
}

/// Connect using `$GREETD_SOCK` (or the standard runtime socket).
pub fn connect_env() -> Result<GreetdSession, String> {
    GreetdSession::connect_env()
}

/// Returns the greetd socket path discovered from the environment.
pub fn socket_path() -> Option<std::path::PathBuf> {
    greetd_socket_path()
}
