//! Background Unix-domain and TCP socket transport for the QML `Socket` and
//! `SocketServer` types.
//!
//! All blocking I/O runs on background threads. The engine thread only queues
//! writes and drains [`SocketEvent`]s / [`ServerEvent`]s from channels, so a
//! slow peer, connect failure or accept loop never blocks the QML main loop.
//! Dropping a connection shuts down both directions, joins its workers and
//! closes its descriptors; dropping a server listener removes its socket file
//! only when the path still refers to the inode it created.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// `QLocalSocket::LocalSocketError` numeric values (shared with
/// `QAbstractSocket::SocketError`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketErrorKind {
    ConnectionRefused,
    PeerClosed,
    ServerNotFound,
    SocketAccess,
    SocketResource,
    SocketTimeout,
    DatagramTooLarge,
    Connection,
    AddressInUse,
    Unsupported,
    Operation,
    Unknown,
}

impl SocketErrorKind {
    pub fn code(self) -> i32 {
        match self {
            Self::ConnectionRefused => 0,
            Self::PeerClosed => 1,
            Self::ServerNotFound => 2,
            Self::SocketAccess => 3,
            Self::SocketResource => 4,
            Self::SocketTimeout => 5,
            Self::DatagramTooLarge => 6,
            Self::Connection => 7,
            Self::AddressInUse => 8,
            Self::Unsupported => 10,
            Self::Operation => 19,
            Self::Unknown => -1,
        }
    }

    pub fn from_io(err: &io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::ConnectionRefused => Self::ConnectionRefused,
            io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe => Self::PeerClosed,
            io::ErrorKind::NotFound => Self::ServerNotFound,
            io::ErrorKind::PermissionDenied => Self::SocketAccess,
            io::ErrorKind::AddrInUse => Self::AddressInUse,
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Self::SocketTimeout,
            io::ErrorKind::Unsupported => Self::Unsupported,
            _ => Self::Connection,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ConnectionRefused => "connection refused",
            Self::PeerClosed => "peer closed connection",
            Self::ServerNotFound => "server not found",
            Self::SocketAccess => "socket access denied",
            Self::SocketResource => "socket resource error",
            Self::SocketTimeout => "socket timeout",
            Self::DatagramTooLarge => "datagram too large",
            Self::Connection => "socket connection error",
            Self::AddressInUse => "address already in use",
            Self::Unsupported => "unsupported socket operation",
            Self::Operation => "socket operation error",
            Self::Unknown => "unknown socket error",
        }
    }
}

/// Target for a client socket connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectTarget {
    Unix(PathBuf),
    Tcp { host: String, port: u16 },
}

impl ConnectTarget {
    fn connect(&self) -> io::Result<Stream> {
        match self {
            Self::Unix(path) => UnixStream::connect(path).map(Stream::Unix),
            Self::Tcp { host, port } => {
                let timeout = Duration::from_millis(750);
                let mut last_error = None;
                for addr in (host.as_str(), *port).to_socket_addrs()? {
                    match connect_tcp_addr(addr, timeout) {
                        Ok(stream) => return Ok(Stream::Tcp(stream)),
                        Err(err) => last_error = Some(err),
                    }
                }
                Err(last_error.unwrap_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "host resolved to no addresses")
                }))
            }
        }
    }
}

fn connect_tcp_addr(addr: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&addr, timeout)?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// Events delivered from a connection's background thread to the engine.
#[derive(Debug)]
pub enum SocketEvent {
    Connected,
    Data(Vec<u8>),
    Disconnected,
    Error {
        kind: SocketErrorKind,
        message: String,
    },
}

enum Stream {
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl Stream {
    fn try_clone(&self) -> io::Result<Self> {
        match self {
            Self::Unix(stream) => stream.try_clone().map(Self::Unix),
            Self::Tcp(stream) => stream.try_clone().map(Self::Tcp),
        }
    }

    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        match self {
            Self::Unix(stream) => stream.shutdown(how),
            Self::Tcp(stream) => stream.shutdown(how),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Unix(stream) => stream.flush(),
            Self::Tcp(stream) => stream.flush(),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Unix(stream) => stream.read(buf),
            Self::Tcp(stream) => stream.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Unix(stream) => stream.write(buf),
            Self::Tcp(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Unix(stream) => stream.flush(),
            Self::Tcp(stream) => stream.flush(),
        }
    }
}

/// An accepted server-side stream handed to the engine thread.
pub struct AcceptedStream {
    stream: Stream,
}

impl AcceptedStream {
    pub fn unix(stream: UnixStream) -> Self {
        Self {
            stream: Stream::Unix(stream),
        }
    }

    pub fn tcp(stream: TcpStream) -> Self {
        Self {
            stream: Stream::Tcp(stream),
        }
    }
}

impl std::fmt::Debug for AcceptedStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AcceptedStream")
    }
}

enum WriterMsg {
    Data(Vec<u8>),
    Flush(SyncSender<bool>),
    Shutdown,
}

struct ConnectionControl {
    shutdown: AtomicBool,
    stream: Mutex<Option<Stream>>,
    writer_tx: Mutex<Option<Sender<WriterMsg>>>,
    writer_thread: Mutex<Option<JoinHandle<()>>>,
}

impl ConnectionControl {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            shutdown: AtomicBool::new(false),
            stream: Mutex::new(None),
            writer_tx: Mutex::new(None),
            writer_thread: Mutex::new(None),
        })
    }

    fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Ok(mut tx) = self.writer_tx.lock() {
            if let Some(tx) = tx.take() {
                let _ = tx.send(WriterMsg::Shutdown);
            }
        }
        if let Ok(stream) = self.stream.lock() {
            if let Some(stream) = stream.as_ref() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

/// Client/accepted bidirectional socket connection with background reader and
/// writer threads.
pub struct SocketConnection {
    control: Arc<ConnectionControl>,
    events: Receiver<SocketEvent>,
    reader_thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for SocketConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocketConnection")
            .field("shutdown", &self.control.shutdown.load(Ordering::SeqCst))
            .finish()
    }
}

impl SocketConnection {
    /// Connect synchronously on the calling thread and then start background
    /// reader/writer workers. Useful for tests and accepted streams.
    pub fn connect(target: &ConnectTarget) -> io::Result<Self> {
        let stream = target.connect()?;
        Ok(Self::from_accepted(AcceptedStream { stream }))
    }

    /// Start a background connect attempt. The returned connection emits
    /// [`SocketEvent::Connected`] or [`SocketEvent::Error`] through its event
    /// receiver, so callers never block on host resolution or connect.
    pub fn connect_background(target: ConnectTarget) -> Self {
        let control = ConnectionControl::new();
        let (tx, rx) = mpsc::channel();
        let thread_control = control.clone();
        let reader = thread::Builder::new()
            .name("Kani-socket-connect".into())
            .spawn(move || {
                let stream = match target.connect() {
                    Ok(stream) => stream,
                    Err(err) => {
                        if thread_control.shutdown.load(Ordering::SeqCst) {
                            let _ = tx.send(SocketEvent::Disconnected);
                        } else {
                            let _ = tx.send(SocketEvent::Error {
                                kind: SocketErrorKind::from_io(&err),
                                message: err.to_string(),
                            });
                        }
                        return;
                    }
                };
                if thread_control.shutdown.load(Ordering::SeqCst) {
                    let _ = tx.send(SocketEvent::Disconnected);
                    return;
                }
                if let Err(err) = start_workers(&thread_control, &stream, &tx) {
                    let _ = tx.send(SocketEvent::Error {
                        kind: SocketErrorKind::from_io(&err),
                        message: err.to_string(),
                    });
                    return;
                }
                if tx.send(SocketEvent::Connected).is_err() {
                    thread_control.shutdown();
                    return;
                }
                read_loop(&thread_control, stream, &tx);
            })
            .ok();
        Self {
            control,
            events: rx,
            reader_thread: reader,
        }
    }

    pub fn from_accepted(accepted: AcceptedStream) -> Self {
        let control = ConnectionControl::new();
        let (tx, rx) = mpsc::channel();
        let stream = accepted.stream;
        // Set up the queued writer before returning so an immediate
        // `write()` from an `onSocketConnected` handler is never dropped.
        match start_workers(&control, &stream, &tx) {
            Ok(()) => {
                let reader_control = control.clone();
                let reader = thread::Builder::new()
                    .name("Kani-socket-reader".into())
                    .spawn(move || read_loop(&reader_control, stream, &tx))
                    .ok();
                Self {
                    control,
                    events: rx,
                    reader_thread: reader,
                }
            }
            Err(err) => {
                let _ = tx.send(SocketEvent::Error {
                    kind: SocketErrorKind::from_io(&err),
                    message: err.to_string(),
                });
                Self {
                    control,
                    events: rx,
                    reader_thread: None,
                }
            }
        }
    }

    /// Queue bytes for the background writer. Returns false when the
    /// connection is closed or already shutting down.
    pub fn write(&self, data: &[u8]) -> bool {
        if self.control.shutdown.load(Ordering::SeqCst) {
            return false;
        }
        let Ok(tx) = self.control.writer_tx.lock() else {
            return false;
        };
        tx.as_ref()
            .map(|tx| tx.send(WriterMsg::Data(data.to_vec())).is_ok())
            .unwrap_or(false)
    }

    /// Ask the writer to flush all queued data and wait briefly for it.
    pub fn flush(&self) -> bool {
        if self.control.shutdown.load(Ordering::SeqCst) {
            return false;
        }
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        let sent = self
            .control
            .writer_tx
            .lock()
            .ok()
            .and_then(|tx| {
                tx.as_ref()
                    .map(|tx| tx.send(WriterMsg::Flush(ack_tx)).is_ok())
            })
            .unwrap_or(false);
        if !sent {
            return false;
        }
        ack_rx.recv_timeout(Duration::from_millis(500)).unwrap_or(false)
    }

    /// Non-blocking event drain.
    pub fn try_recv(&self) -> Option<SocketEvent> {
        self.events.try_recv().ok()
    }

    /// Wait for the next event for at most `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<SocketEvent> {
        match self.events.recv_timeout(timeout) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(SocketEvent::Disconnected),
        }
    }

    /// Signal shutdown without blocking; workers exit shortly afterwards.
    pub fn shutdown(&self) {
        self.control.shutdown();
    }

    pub fn is_shutdown(&self) -> bool {
        self.control.shutdown.load(Ordering::SeqCst)
    }
}

impl Drop for SocketConnection {
    fn drop(&mut self) {
        self.control.shutdown();
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
        let writer = self
            .control
            .writer_thread
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(handle) = writer {
            let _ = handle.join();
        }
        if let Ok(mut stream) = self.control.stream.lock() {
            stream.take();
        }
    }
}

fn start_workers(
    control: &Arc<ConnectionControl>,
    stream: &Stream,
    events: &Sender<SocketEvent>,
) -> io::Result<()> {
    let writer_stream = stream.try_clone()?;
    let shutdown_stream = stream.try_clone()?;
    if let Ok(mut slot) = control.stream.lock() {
        *slot = Some(shutdown_stream);
    }
    let (tx, rx) = mpsc::channel::<WriterMsg>();
    if let Ok(mut slot) = control.writer_tx.lock() {
        *slot = Some(tx);
    }
    let writer_control = control.clone();
    let event_tx = events.clone();
    let writer = thread::Builder::new()
        .name("Kani-socket-writer".into())
        .spawn(move || writer_loop(writer_stream, rx, writer_control, event_tx))?;
    if let Ok(mut slot) = control.writer_thread.lock() {
        *slot = Some(writer);
    }
    Ok(())
}

fn writer_loop(
    mut stream: Stream,
    rx: Receiver<WriterMsg>,
    control: Arc<ConnectionControl>,
    events: Sender<SocketEvent>,
) {
    while !control.shutdown.load(Ordering::SeqCst) {
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(WriterMsg::Data(data)) => {
                if let Err(err) = stream.write_all(&data) {
                    if !control.shutdown.load(Ordering::SeqCst) {
                        let _ = events.send(SocketEvent::Error {
                            kind: SocketErrorKind::from_io(&err),
                            message: err.to_string(),
                        });
                    }
                    break;
                }
            }
            Ok(WriterMsg::Flush(ack)) => {
                let ok = stream.flush().is_ok();
                let _ = ack.send(ok);
            }
            Ok(WriterMsg::Shutdown) => break,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = stream.flush();
}

fn read_loop(control: &Arc<ConnectionControl>, mut stream: Stream, events: &Sender<SocketEvent>) {
    let mut buffer = [0u8; 8192];
    loop {
        if control.shutdown.load(Ordering::SeqCst) {
            break;
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                if events.send(SocketEvent::Data(buffer[..read].to_vec())).is_err() {
                    break;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                if !control.shutdown.load(Ordering::SeqCst) {
                    let _ = events.send(SocketEvent::Error {
                        kind: SocketErrorKind::from_io(&err),
                        message: err.to_string(),
                    });
                }
                break;
            }
        }
    }
    if !control.shutdown.load(Ordering::SeqCst) {
        let _ = events.send(SocketEvent::Disconnected);
    } else {
        let _ = events.send(SocketEvent::Disconnected);
    }
}

/// Events from a background `SocketServer` accept loop.
#[derive(Debug)]
pub enum ServerEvent {
    Connection(AcceptedStream),
    Error(String),
}

struct ServerControl {
    shutdown: AtomicBool,
}

/// Unix-domain listening socket with a background accept thread.
pub struct SocketServerHandle {
    path: PathBuf,
    socket_id: Option<(u64, u64)>,
    control: Arc<ServerControl>,
    accept_thread: Option<JoinHandle<()>>,
    events: Receiver<ServerEvent>,
}

impl std::fmt::Debug for SocketServerHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocketServerHandle")
            .field("path", &self.path)
            .finish()
    }
}

impl SocketServerHandle {
    pub fn bind(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        if std::fs::symlink_metadata(&path).is_ok() {
            match UnixStream::connect(&path) {
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!("socket already in use: {}", path.display()),
                    ));
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        let socket_id = std::fs::symlink_metadata(&path)
            .ok()
            .map(|meta| (meta.dev(), meta.ino()));
        let (tx, rx) = mpsc::channel();
        let control = Arc::new(ServerControl {
            shutdown: AtomicBool::new(false),
        });
        let accept_control = control.clone();
        let accept = thread::Builder::new()
            .name("Kani-socket-accept".into())
            .spawn(move || accept_loop(listener, accept_control, tx))
            .ok();
        Ok(Self {
            path,
            socket_id,
            control,
            accept_thread: accept,
            events: rx,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn try_recv(&self) -> Option<ServerEvent> {
        self.events.try_recv().ok()
    }

    pub fn shutdown(&self) {
        self.control.shutdown.store(true, Ordering::SeqCst);
    }

    fn remove_socket_file(&self) {
        if let Some((dev, ino)) = self.socket_id {
            if let Ok(meta) = std::fs::symlink_metadata(&self.path) {
                if meta.dev() == dev && meta.ino() == ino {
                    let _ = std::fs::remove_file(&self.path);
                }
            }
        }
    }
}

impl Drop for SocketServerHandle {
    fn drop(&mut self) {
        self.control.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        self.remove_socket_file();
    }
}

fn accept_loop(
    listener: UnixListener,
    control: Arc<ServerControl>,
    tx: Sender<ServerEvent>,
) {
    while !control.shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _addr)) => {
                if tx
                    .send(ServerEvent::Connection(AcceptedStream::unix(stream)))
                    .is_err()
                {
                    break;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(3));
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                if control.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let _ = tx.send(ServerEvent::Error(err.to_string()));
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn unix_round_trip_and_partial_chunks() {
        let dir = std::env::temp_dir().join(format!(
            "kani-socket-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("server.sock");
        let server = SocketServerHandle::bind(&path).unwrap();
        let client = SocketConnection::connect_background(ConnectTarget::Unix(path.clone()));
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut connected = false;
        while Instant::now() < deadline {
            while let Some(event) = client.try_recv() {
                if matches!(event, SocketEvent::Connected) {
                    connected = true;
                }
            }
            if connected {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(connected);
        let accepted = loop {
            match server.try_recv() {
                Some(ServerEvent::Connection(stream)) => break stream,
                _ => thread::sleep(Duration::from_millis(5)),
            }
        };
        let peer = SocketConnection::from_accepted(accepted);
        assert!(client.write(b"hello"));
        assert!(client.flush());
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut received = Vec::new();
        while Instant::now() < deadline && received != b"hello" {
            while let Some(event) = peer.try_recv() {
                if let SocketEvent::Data(data) = event {
                    received.extend_from_slice(&data);
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(received, b"hello");
        drop(client);
        drop(peer);
        drop(server);
        assert!(!path.exists(), "socket file must be removed on drop");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tcp_round_trip() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accept = thread::spawn(move || listener.accept().unwrap().0);
        let client = SocketConnection::connect_background(ConnectTarget::Tcp {
            host: "127.0.0.1".into(),
            port,
        });
        let stream = accept.join().unwrap();
        let peer = SocketConnection::from_accepted(AcceptedStream::tcp(stream));
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut connected = false;
        while Instant::now() < deadline && !connected {
            if let Some(SocketEvent::Connected) = client.try_recv() {
                connected = true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(connected);
        client.write(b"ping");
        client.flush();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut received = Vec::new();
        while Instant::now() < deadline && received != b"ping" {
            while let Some(event) = peer.try_recv() {
                if let SocketEvent::Data(data) = event {
                    received.extend_from_slice(&data);
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(received, b"ping");
    }
}
