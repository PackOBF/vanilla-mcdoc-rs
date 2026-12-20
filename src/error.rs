use std::fmt;

/// Errors returned by `vanilla-mcdoc-rs` operations.
#[derive(Debug)]
pub enum Error {
    /// Failed to parse or serialize JSON.
    Json(serde_json::Error),
    /// Invalid Minecraft version string.
    InvalidVersion(String),
    /// Invalid or unsupported asset root kind.
    UnsupportedAssetKind(String),
    /// Root JSON value did not match the expected container type.
    InvalidRootType {
        /// Expected JSON type name (e.g. `"object"`).
        expected: &'static str,
    },
    /// Internal or embedded mcdoc schema error.
    Schema(String),
    /// Recursion depth limit exceeded while walking nested JSON or schema definitions.
    MaxDepthExceeded(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(err) => write!(f, "JSON error: {err}"),
            Self::InvalidVersion(raw) => write!(f, "invalid Minecraft version: {raw:?}"),
            Self::UnsupportedAssetKind(kind) => write!(f, "unsupported asset kind: {kind:?}"),
            Self::InvalidRootType { expected } => {
                write!(f, "invalid JSON root type: expected {expected}")
            }
            Self::Schema(msg) => write!(f, "schema error: {msg}"),
            Self::MaxDepthExceeded(limit) => {
                write!(f, "maximum recursion depth ({limit}) exceeded")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(err) => Some(err),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

/// Convenience result alias for `vanilla-mcdoc-rs`.
pub type Result<T> = std::result::Result<T, Error>;
