//! Display address parsing and pluggable stream transport.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use super::X11Error;

/// A parsed `DISPLAY` target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayTarget {
    pub host: DisplayHost,
    pub display: u16,
    pub screen: usize,
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplayHost {
    Unix,
    Tcp(String),
}

impl DisplayTarget {
    /// Resolve a standard `[host]:display[.screen]` string.
    pub fn parse(display: &str) -> Result<Self, X11Error> {
        let trimmed = display.trim();
        if trimmed.is_empty() {
            return Err(X11Error::InvalidDisplay(display.to_string()));
        }
        let (host_part, rest) = if let Some(rest) = trimmed.strip_prefix('[') {
            let end = rest
                .find(']')
                .ok_or_else(|| X11Error::InvalidDisplay(display.to_string()))?;
            let host = &rest[..end];
            let after = &rest[end + 1..];
            let after = after
                .strip_prefix(':')
                .ok_or_else(|| X11Error::InvalidDisplay(display.to_string()))?;
            (host, after)
        } else if let Some((host, rest)) = trimmed.rsplit_once(':') {
            (host, rest)
        } else {
            return Err(X11Error::InvalidDisplay(display.to_string()));
        };

        let (display_part, screen_part) = match rest.split_once('.') {
            Some((display, screen)) => (display, Some(screen)),
            None => (rest, None),
        };
        if display_part.is_empty() || !display_part.chars().all(|c| c.is_ascii_digit()) {
            return Err(X11Error::InvalidDisplay(display.to_string()));
        }
        let display_number: u32 = display_part
            .parse()
            .map_err(|_| X11Error::InvalidDisplay(display.to_string()))?;
        if display_number > 65535 {
            return Err(X11Error::InvalidDisplay(display.to_string()));
        }
        let screen = match screen_part {
            Some(value) if !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) => value
                .parse::<usize>()
                .map_err(|_| X11Error::InvalidDisplay(display.to_string()))?,
            Some(_) => return Err(X11Error::InvalidDisplay(display.to_string())),
            None => 0,
        };
        let host = if host_part.is_empty() || host_part.eq_ignore_ascii_case("unix") {
            DisplayHost::Unix
        } else {
            DisplayHost::Tcp(host_part.to_string())
        };
        Ok(Self {
            host,
            display: display_number as u16,
            screen,
            raw: trimmed.to_string(),
        })
    }

    pub fn unix_path(&self) -> PathBuf {
        PathBuf::from(format!("/tmp/.X11-unix/X{}", self.display))
    }

    pub fn tcp_port(&self) -> u16 {
        6000u16.saturating_add(self.display)
    }
}

/// Minimal stream abstraction implemented by `UnixStream`/`TcpStream`, so the
/// wire client can be tested against an injected socket or fake transport.
pub trait Transport: Read + Write + Send {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()>;
    fn set_write_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()>;
    fn shutdown(&mut self) -> io::Result<()>;
}

impl Transport for UnixStream {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        UnixStream::set_read_timeout(self, timeout)
    }
    fn set_write_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        UnixStream::set_write_timeout(self, timeout)
    }
    fn shutdown(&mut self) -> io::Result<()> {
        UnixStream::shutdown(self, std::net::Shutdown::Both)
    }
}

impl Transport for TcpStream {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, timeout)
    }
    fn set_write_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_write_timeout(self, timeout)
    }
    fn shutdown(&mut self) -> io::Result<()> {
        TcpStream::shutdown(self, std::net::Shutdown::Both)
    }
}

/// A named wrapper useful for tests or when a caller wants to inspect a Unix
/// transport explicitly.
pub struct UnixStreamTransport(pub UnixStream);

impl Read for UnixStreamTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for UnixStreamTransport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Transport for UnixStreamTransport {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(timeout)
    }
    fn set_write_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(timeout)
    }
    fn shutdown(&mut self) -> io::Result<()> {
        self.0.shutdown(std::net::Shutdown::Both)
    }
}

impl DisplayTarget {
    /// Open the transport for this display with bounded connect timeouts.
    pub fn connect(&self, timeout: Duration) -> Result<Box<dyn Transport>, X11Error> {
        match &self.host {
            DisplayHost::Unix => {
                let path = self.unix_path();
                let stream = UnixStream::connect(&path)?;
                stream.set_read_timeout(Some(timeout))?;
                stream.set_write_timeout(Some(timeout))?;
                Ok(Box::new(stream))
            }
            DisplayHost::Tcp(host) => {
                let address = (host.as_str(), self.tcp_port());
                let mut last_error = None;
                for candidate in address.to_socket_addrs()? {
                    match TcpStream::connect_timeout(&candidate, timeout) {
                        Ok(stream) => {
                            stream.set_read_timeout(Some(timeout))?;
                            stream.set_write_timeout(Some(timeout))?;
                            let _ = stream.set_nodelay(true);
                            return Ok(Box::new(stream));
                        }
                        Err(error) => last_error = Some(error),
                    }
                }
                Err(last_error
                    .map(X11Error::Io)
                    .unwrap_or_else(|| X11Error::InvalidDisplay(self.raw.clone())))
            }
        }
    }
}
