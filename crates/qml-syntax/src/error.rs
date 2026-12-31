//! Error types for the QML parser.

use std::fmt;
use std::path::PathBuf;

/// A syntax error with a 1-based source position.
///
/// `column` counts Unicode scalar values (not bytes) from the start of the
/// line. Tabs count as one column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based source line.
    pub line: usize,
    /// 1-based source column.
    pub column: usize,
    /// Human-readable description of the problem.
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "QML parse error at line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

impl std::error::Error for ParseError {}

/// Error returned by [`crate::parse_str`], [`crate::parse_file`] and
/// [`crate::parse_object`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The source text is not valid QML according to this parser.
    Parse(ParseError),
    /// A file could not be read from disk.
    Io {
        /// Path that failed to load.
        path: PathBuf,
        /// Operating-system error message.
        message: String,
    },
}

impl Error {
    /// Build a parse error at `line`/`column`.
    pub fn parse(message: impl Into<String>, line: usize, column: usize) -> Self {
        Self::Parse(ParseError {
            line,
            column,
            message: message.into(),
        })
    }

    /// Build an I/O error for `path`.
    pub fn io(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self::Io {
            path: path.into(),
            message: message.into(),
        }
    }

    /// Parsed source line, when this is a syntax error.
    pub fn line(&self) -> Option<usize> {
        match self {
            Self::Parse(error) => Some(error.line),
            Self::Io { .. } => None,
        }
    }

    /// Parsed source column, when this is a syntax error.
    pub fn column(&self) -> Option<usize> {
        match self {
            Self::Parse(error) => Some(error.column),
            Self::Io { .. } => None,
        }
    }

    /// Error text without the position prefix.
    pub fn message(&self) -> &str {
        match self {
            Self::Parse(error) => &error.message,
            Self::Io { message, .. } => message,
        }
    }

    /// The structured syntax error, if any.
    pub fn parse_error(&self) -> Option<&ParseError> {
        match self {
            Self::Parse(error) => Some(error),
            Self::Io { .. } => None,
        }
    }
}

impl From<ParseError> for Error {
    fn from(error: ParseError) -> Self {
        Self::Parse(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(error) => error.fmt(f),
            Self::Io { path, message } => {
                write!(f, "failed to read '{}': {message}", path.display())
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Parse(error) => Some(error),
            Self::Io { .. } => None,
        }
    }
}

/// Result alias used by this crate.
pub type Result<T> = std::result::Result<T, Error>;
