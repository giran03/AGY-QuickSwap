use crate::error::AppError;
use crate::settings::Settings;
use std::path::{Path, PathBuf};

/// Resolved filesystem locations for Antigravity Desktop on Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityPaths {
    pub exe_path: PathBuf,
    pub appdata_dir: PathBuf,
}

impl AntigravityPaths {
    pub fn state_db_path(&self) -> PathBuf {
        self.appdata_dir
            .join("User")
            .join("globalStorage")
            .join("state.vscdb")
    }

    pub fn app_storage_path(&self) -> PathBuf {
        self.appdata_dir.join("app_storage.json")
    }

    pub fn cred_scope_path(&self) -> PathBuf {
        self.appdata_dir.join("credential-user-scope")
    }

    pub fn lockfile_path(&self) -> PathBuf {
        self.appdata_dir.join("lockfile")
    }

    pub fn install_dir(&self) -> Option<&Path> {
        self.exe_path.parent()
    }
}

/// Resolves Antigravity executable and AppData paths using settings overrides or Windows defaults.
pub fn resolve_paths(settings: &Settings) -> Result<AntigravityPaths, AppError> {
    let exe_path = match settings
        .antigravity_exe_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => PathBuf::from(custom),
        None => {
            let local_app_data = dirs::data_local_dir().ok_or_else(|| {
                AppError::AntigravityNotFound("could not resolve LOCALAPPDATA".into())
            })?;
            local_app_data
                .join("Programs")
                .join("antigravity")
                .join("Antigravity.exe")
        }
    };

    let appdata_dir = match settings
        .antigravity_appdata_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => PathBuf::from(custom),
        None => {
            let app_data = dirs::data_dir().ok_or_else(|| {
                AppError::AntigravityNotFound("could not resolve APPDATA".into())
            })?;
            app_data.join("Antigravity")
        }
    };

    Ok(AntigravityPaths {
        exe_path,
        appdata_dir,
    })
}

/// Returns `%LOCALAPPDATA%\AGY-QuickSwap\vault`.
pub fn default_vault_dir() -> Result<PathBuf, AppError> {
    let local_app_data = dirs::data_local_dir()
        .ok_or_else(|| AppError::Io("could not resolve LOCALAPPDATA".into()))?;
    Ok(local_app_data.join("AGY-QuickSwap").join("vault"))
}
