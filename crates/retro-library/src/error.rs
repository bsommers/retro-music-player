use std::fmt;
use std::path::PathBuf;

use crate::config::ConfigError;

pub type Result<T> = std::result::Result<T, LibraryError>;

#[derive(Debug)]
pub enum LibraryError {
    /// Filesystem failure, with the path that was being touched.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The config file exists but is not valid JSON for this schema.
    ConfigParse {
        path: PathBuf,
        message: String,
    },
    /// The config parsed but failed validation.
    ConfigInvalid(Vec<ConfigError>),
    /// Network-level failure (DNS, connect, timeout, TLS).
    Network {
        url: String,
        message: String,
    },
    /// The server answered with a non-success status.
    Http {
        url: String,
        status: u16,
    },
    /// A response or archive member exceeded its size cap.
    TooLarge {
        what: String,
        limit: u64,
    },
    /// A page was fetched but did not look like what the parser expects.
    Parse {
        source_id: String,
        message: String,
    },
    Archive {
        archive: String,
        message: String,
    },
    Database(String),
    UnknownSource(String),
    /// The source is configured in a way that cannot work, or was asked to
    /// do something it does not support.
    Unsupported(String),
    /// A curated collection is only published as a bundle that has to be
    /// imported first. `message` explains where to get it and where to put it.
    CollectionNotImported {
        source_id: String,
        message: String,
    },
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {}", path.display(), source),
            Self::ConfigParse { path, message } => {
                write!(f, "config file {} is not valid: {}", path.display(), message)
            }
            Self::ConfigInvalid(errors) => {
                write!(f, "invalid configuration: ")?;
                for (i, e) in errors.iter().enumerate() {
                    if i > 0 {
                        write!(f, "; ")?;
                    }
                    write!(f, "{e}")?;
                }
                Ok(())
            }
            Self::Network { url, message } => write!(f, "could not reach {url}: {message}"),
            Self::Http { url, status } => write!(f, "{url} answered HTTP {status}"),
            Self::TooLarge { what, limit } => {
                write!(f, "{what} is larger than the {} MB limit", limit / (1024 * 1024))
            }
            Self::Parse { source_id, message } => write!(f, "{source_id}: {message}"),
            Self::Archive { archive, message } => write!(f, "archive {archive}: {message}"),
            Self::Database(message) => write!(f, "catalog cache: {message}"),
            Self::UnknownSource(id) => write!(f, "no library source with id '{id}'"),
            Self::Unsupported(message) => f.write_str(message),
            Self::CollectionNotImported { message, .. } => f.write_str(message),
        }
    }
}

impl std::error::Error for LibraryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for LibraryError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(e.to_string())
    }
}

/// Attach a path to an `io::Error`.
pub(crate) fn io_err(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> LibraryError {
    let path = path.into();
    move |source| LibraryError::Io { path, source }
}
