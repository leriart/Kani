//! Pure-Rust Quickshell.Io primitives: file watching, process spawning, raw
//! audio-level normalization and IPC handler registry.

pub mod fileview;
pub mod datastream;
pub mod ipc;
pub mod process;
pub mod raw_levels;
pub mod socket;

pub use fileview::{
    FileAdapter, FileError, FileEvent, FileSystem, FileView, JsonAdapter, StdFileSystem,
};
pub use ipc::{IpcError, IpcFunction, IpcHandler, IpcRegistry, IpcRequest};
pub use process::{Process, ProcessConfig, ProcessEvent, ProcessState};
pub use datastream::{CollectorBuffer, SplitBuffer};
pub use socket::{
    AcceptedStream, ConnectTarget, ServerEvent, SocketConnection, SocketErrorKind, SocketEvent,
    SocketServerHandle,
};
pub use raw_levels::{
    cava_stdout_config, RawLevelSource, RawLevels, DEFAULT_NOISE_FLOOR, DEFAULT_RAW_LEVELS_BANDS,
    DEFAULT_REFERENCE_RATE, MAX_RAW_FRAME_BYTES, RAW_LEVELS_FULL_SCALE,
};
