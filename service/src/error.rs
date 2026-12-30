use std::fmt;
use std::io;

/// Why something did not work
#[derive(Debug)]
pub enum Error {
    /// Reading the file would make OneDrive download it. Only fetch.rs does that, when its owner opens the file
    OnlineOnly,
    /// Somebody chose something else in the meantime
    Cancelled,
    /// The file cannot be shown. The text is meant for the person using the app
    File(String),
    /// A foreseeable problem. The interface has its own text for the code; the rest is the technical detail
    Known(&'static str, String),
    Io(io::Error),
    Index(rusqlite::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Known(code, _) => Some(code),
            _ => None,
        }
    }

    pub fn is_missing_file(&self) -> bool {
        matches!(self, Self::Io(e) if e.kind() == io::ErrorKind::NotFound)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::OnlineOnly => write!(f, "The file is only in OneDrive"),
            Self::Cancelled => write!(f, "cancelled"),
            Self::File(text) => write!(f, "{text}"),
            Self::Known(code, detail) if detail.is_empty() => write!(f, "{code}"),
            Self::Known(_, detail) => write!(f, "{detail}"),
            Self::Io(e) => write!(f, "{e}"),
            Self::Index(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Index(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Io(e.into())
    }
}
