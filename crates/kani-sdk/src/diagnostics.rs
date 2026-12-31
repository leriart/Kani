// SPDX-License-Identifier: AGPL-3.0-only
//! Structured diagnostics and log records emitted by the SDK.

use std::fmt;
use std::path::PathBuf;

/// Severity of an SDK diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SdkSeverity {
    Info,
    Warning,
    Error,
}

impl SdkSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

impl fmt::Display for SdkSeverity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Origin of a diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiagnosticSource {
    Qml,
    Runtime,
    Session,
    Render,
    Ipc,
    Service,
    Reload,
    Shader,
    Host,
    Asset,
}

impl DiagnosticSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Qml => "qml",
            Self::Runtime => "runtime",
            Self::Session => "session",
            Self::Render => "render",
            Self::Ipc => "ipc",
            Self::Service => "service",
            Self::Reload => "reload",
            Self::Shader => "shader",
            Self::Host => "host",
            Self::Asset => "asset",
        }
    }
}

impl fmt::Display for DiagnosticSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A single diagnostic, optionally tied to a source position and reload
/// generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkDiagnostic {
    pub severity: SdkSeverity,
    pub source: DiagnosticSource,
    pub message: String,
    pub line: Option<usize>,
    pub path: Option<PathBuf>,
    pub generation: u64,
}

impl SdkDiagnostic {
    pub fn new(
        severity: SdkSeverity,
        source: DiagnosticSource,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            source,
            message: message.into(),
            line: None,
            path: None,
            generation: 0,
        }
    }

    pub fn error(source: DiagnosticSource, message: impl Into<String>) -> Self {
        Self::new(SdkSeverity::Error, source, message)
    }

    pub fn warning(source: DiagnosticSource, message: impl Into<String>) -> Self {
        Self::new(SdkSeverity::Warning, source, message)
    }

    pub fn info(source: DiagnosticSource, message: impl Into<String>) -> Self {
        Self::new(SdkSeverity::Info, source, message)
    }

    pub fn with_line(mut self, line: usize) -> Self {
        self.line = Some(line);
        self
    }

    pub fn with_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn with_generation(mut self, generation: u64) -> Self {
        self.generation = generation;
        self
    }

    /// Stable identity used for per-document diagnostic deduplication.
    pub(crate) fn dedupe_key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.source.as_str(),
            self.severity.as_str(),
            self.line.map(|l| l.to_string()).unwrap_or_default(),
            self.path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            self.message
        )
    }
}

impl fmt::Display for SdkDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.severity, self.source)?;
        if let Some(path) = &self.path {
            write!(f, " {}", path.display())?;
        }
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        write!(f, ": {}", self.message)
    }
}

/// Log level used by the SDK log sink.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn from_severity(severity: SdkSeverity) -> Self {
        match severity {
            SdkSeverity::Info => Self::Info,
            SdkSeverity::Warning => Self::Warn,
            SdkSeverity::Error => Self::Error,
        }
    }
}

/// Log record passed to the optional log sink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecord {
    pub level: LogLevel,
    pub target: String,
    pub message: String,
    pub generation: u64,
}

impl LogRecord {
    pub fn new(
        level: LogLevel,
        target: impl Into<String>,
        message: impl Into<String>,
        generation: u64,
    ) -> Self {
        Self {
            level,
            target: target.into(),
            message: message.into(),
            generation,
        }
    }
}

impl fmt::Display for LogRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} [{}] {}", self.level, self.target, self.message)
    }
}

/// Parse a diagnostic string emitted by `kani-engine` / `qml-runtime`.
///
/// The engine formats runtime diagnostics as `warning: message`,
/// `error: message` or `info: message`; bridge diagnostics are plain warnings.
pub(crate) fn parse_engine_diagnostic(raw: &str, generation: u64) -> SdkDiagnostic {
    let (severity, message) = if let Some(rest) = raw.strip_prefix("error: ") {
        (SdkSeverity::Error, rest)
    } else if let Some(rest) = raw.strip_prefix("warning: ") {
        (SdkSeverity::Warning, rest)
    } else if let Some(rest) = raw.strip_prefix("info: ") {
        (SdkSeverity::Info, rest)
    } else if raw.starts_with("error:") {
        (SdkSeverity::Error, raw.trim_start_matches("error:").trim())
    } else if raw.starts_with("warning:") {
        (
            SdkSeverity::Warning,
            raw.trim_start_matches("warning:").trim(),
        )
    } else {
        (SdkSeverity::Warning, raw)
    };
    SdkDiagnostic::new(severity, DiagnosticSource::Qml, message).with_generation(generation)
}
