use serde::Serialize;
use std::path::Path;
use thiserror::Error;

/// Typed application error serialized across the Tauri IPC boundary.
#[derive(Debug, Error, Serialize)]
#[serde(tag = "code", content = "message")]
pub enum AppError {
    #[error("Antigravity installation or data folder not found: {0}")]
    AntigravityNotFound(String),

    #[error("Antigravity auth state is missing or incomplete: {0}")]
    AuthStateMissing(String),

    #[error("Invalid account payload: {0}")]
    InvalidPayload(String),

    #[error("Antigravity is still running (PIDs: {pids:?})")]
    ProcessStillRunning { pids: Vec<u32> },

    #[error("Profile not found: {0}")]
    ProfileNotFound(String),

    #[error("No rollback snapshot is available")]
    RollbackUnavailable,

    #[error("DPAPI encryption error: {0}")]
    Crypto(String),

    #[error("SQLite error: {0}")]
    Sqlite(String),

    #[error("I/O error: {0}")]
    Io(String),

    #[error("Settings error: {0}")]
    Settings(String),
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err.to_string())
    }
}

/// Atomically writes `bytes` to `path` via a sibling `.tmp` file.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        "{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
    );
    let tmp_path = path.with_file_name(tmp_name);
    std::fs::write(&tmp_path, bytes)?;

    if std::fs::rename(&tmp_path, path).is_err() {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        std::fs::rename(&tmp_path, path)?;
    }
    Ok(())
}
