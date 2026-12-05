#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },
    #[error("{field}: {message}")]
    Validation { field: String, message: String },
    #[error("{0}")]
    Conflict(String),
    /// Putting a task in progress while a timer is on something else; the message is the conflict as JSON.
    #[error("{}", serde_json::to_string(.0).unwrap_or_default())]
    TimerConflict(Box<crate::model::TimerConflict>),
    #[error("invalid hlc timestamp: {0}")]
    InvalidHlc(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// The database is encrypted and the key does not open it (or the file is not a database at all).
    #[cfg(feature = "db")]
    #[error("the database key does not open this database")]
    WrongKey,
    /// The linked SQLite library has no SQLCipher, so nothing would be encrypted.
    #[cfg(feature = "db")]
    #[error("SQLCipher is not available in this build")]
    NotSqlcipher,
    /// The plaintext database to be encrypted is itself damaged (integrity check failed, or not readable).
    #[cfg(feature = "db")]
    #[error("the database is damaged: {0}")]
    SourceCorrupt(String),
    /// Encrypting an existing plaintext database failed; the original is untouched.
    #[cfg(feature = "db")]
    #[error("encrypting the database failed: {0}")]
    Encrypt(String),
    #[cfg(feature = "db")]
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[cfg(feature = "db")]
    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

impl Error {
    pub fn validation(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Validation {
            field: field.into(),
            message: message.into(),
        }
    }

    /// Stable machine-readable code for the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotFound { .. } => "not_found",
            Error::Validation { .. } => "validation",
            Error::Conflict(_) => "conflict",
            Error::TimerConflict(_) => "timer_conflict",
            Error::InvalidHlc(_) => "invalid_hlc",
            Error::Json(_) => "json",
            #[cfg(feature = "db")]
            Error::Db(_) | Error::Migrate(_) => "database",
            #[cfg(feature = "db")]
            Error::WrongKey => "wrong_key",
            #[cfg(feature = "db")]
            Error::NotSqlcipher => "not_sqlcipher",
            #[cfg(feature = "db")]
            Error::Encrypt(_) => "encrypt",
            #[cfg(feature = "db")]
            Error::SourceCorrupt(_) => "corrupt",
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
