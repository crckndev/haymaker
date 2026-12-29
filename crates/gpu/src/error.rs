use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    /// A Windows call failed.
    Windows(windows::core::Error),
    /// A driver interface returned its own status code.
    Driver { call: &'static str, status: i32 },
    /// This PC lacks something the chosen path needs.
    Unsupported(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Windows(e) => write!(f, "{} ({:#010x})", e.message(), e.code().0),
            Self::Driver { call, status } => write!(f, "{call} failed with status {status}"),
            Self::Unsupported(what) => write!(f, "not supported here: {what}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<windows::core::Error> for Error {
    fn from(e: windows::core::Error) -> Self {
        Self::Windows(e)
    }
}
