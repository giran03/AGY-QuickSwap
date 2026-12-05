use crate::error::{atomic_write, AppError};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
    #[default]
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrayLeftClick {
    #[default]
    Menu,
    Manager,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMode {
    Off,
    #[default]
    NotifyMe,
    Automatic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    pub auto_relaunch: bool,
    pub close_to_tray: bool,
    pub antigravity_exe_override: Option<String>,
    pub antigravity_appdata_override: Option<String>,
    pub graceful_close_timeout_ms: u64,
    #[serde(default)]
    pub start_with_windows: bool,
    #[serde(default)]
    pub tray_left_click: TrayLeftClick,
    #[serde(default)]
    pub hotkey_enabled: bool,
    #[serde(default = "default_global_hotkey")]
    pub global_hotkey: String,
    #[serde(default)]
    pub confirm_before_close: bool,
    #[serde(default)]
    pub auto_force_close: bool,
    #[serde(default)]
    pub include_cookies: bool,
    #[serde(default)]
    pub update_mode: UpdateMode,
    #[serde(default)]
    pub last_update_check_at: Option<u64>,
    #[serde(default)]
    pub last_seen_version: Option<String>,
}

fn default_global_hotkey() -> String {
    "Ctrl+Alt+Q".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            auto_relaunch: true,
            close_to_tray: true,
            antigravity_exe_override: None,
            antigravity_appdata_override: None,
            graceful_close_timeout_ms: 8000,
            start_with_windows: false,
            tray_left_click: TrayLeftClick::Menu,
            hotkey_enabled: false,
            global_hotkey: default_global_hotkey(),
            confirm_before_close: false,
            auto_force_close: false,
            include_cookies: false,
            update_mode: UpdateMode::NotifyMe,
            last_update_check_at: None,
            last_seen_version: None,
        }
    }
}

/// Returns `%LOCALAPPDATA%\AGY-QuickSwap\settings.json`.
pub fn default_settings_path() -> Result<PathBuf, AppError> {
    let local_app_data = dirs::data_local_dir()
        .ok_or_else(|| AppError::Settings("could not resolve LOCALAPPDATA".into()))?;
    Ok(local_app_data.join("AGY-QuickSwap").join("settings.json"))
}

/// Loads settings, falling back to `Settings::default()` if the file does not exist.
pub fn load_lenient(path: &Path) -> Result<Settings, AppError> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    load_strict(path)
}

/// Loads settings strictly; fails on missing or invalid JSON without modifying the file.
pub fn load_strict(path: &Path) -> Result<Settings, AppError> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| AppError::Settings(format!("failed to read settings: {e}")))?;
    serde_json::from_str::<Settings>(&raw)
        .map_err(|e| AppError::Settings(format!("invalid settings JSON: {e}")))
}

/// Saves settings atomically as formatted JSON.
pub fn save(path: &Path, settings: &Settings) -> Result<(), AppError> {
    let json = serde_json::to_vec_pretty(settings)
        .map_err(|e| AppError::Settings(format!("failed to serialize settings: {e}")))?;
    atomic_write(path, &json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn lenient_returns_default_when_missing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let loaded = load_lenient(&path).unwrap();
        assert_eq!(loaded, Settings::default());
        assert!(!path.exists());
    }

    #[test]
    fn save_and_strict_load_round_trip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings = Settings {
            theme: ThemeMode::Dark,
            auto_relaunch: false,
            close_to_tray: false,
            antigravity_exe_override: Some("C:\\Custom\\Antigravity.exe".into()),
            antigravity_appdata_override: None,
            graceful_close_timeout_ms: 5000,
            start_with_windows: true,
            tray_left_click: TrayLeftClick::Manager,
            hotkey_enabled: true,
            global_hotkey: "Ctrl+Shift+A".into(),
            confirm_before_close: true,
            auto_force_close: true,
            include_cookies: true,
            update_mode: UpdateMode::Automatic,
            last_update_check_at: Some(1_700_000_000),
            last_seen_version: Some("0.1.0".into()),
        };
        save(&path, &settings).unwrap();
        let loaded = load_strict(&path).unwrap();
        assert_eq!(loaded, settings);
    }

    #[test]
    fn backwards_compatible_deserialization_uses_defaults() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let legacy_json = r#"{
            "theme": "light",
            "auto_relaunch": false,
            "close_to_tray": true,
            "graceful_close_timeout_ms": 6000
        }"#;
        std::fs::write(&path, legacy_json).unwrap();
        let loaded = load_strict(&path).unwrap();
        assert_eq!(loaded.theme, ThemeMode::Light);
        assert!(!loaded.auto_relaunch);
        assert!(loaded.close_to_tray);
        assert_eq!(loaded.graceful_close_timeout_ms, 6000);
        assert!(!loaded.start_with_windows);
        assert_eq!(loaded.tray_left_click, TrayLeftClick::Menu);
        assert!(!loaded.hotkey_enabled);
        assert_eq!(loaded.global_hotkey, "Ctrl+Alt+Q");
        assert!(!loaded.confirm_before_close);
        assert!(!loaded.include_cookies);
    }

    #[test]
    fn strict_load_rejects_malformed_json_without_overwriting() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let malformed = "{ not valid json";
        std::fs::write(&path, malformed).unwrap();

        let err = load_strict(&path).unwrap_err();
        assert!(matches!(err, AppError::Settings(_)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), malformed);
    }
}
