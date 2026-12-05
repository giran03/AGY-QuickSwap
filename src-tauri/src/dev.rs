use crate::core::discovery;
use crate::core::process;
use crate::core::vault::Vault;
use crate::error::AppError;
use crate::settings::{self, Settings};
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::AppHandle;

const MAX_LOG_BYTES: u64 = 256 * 1024;

static DEV_MODE: OnceLock<bool> = OnceLock::new();
static TRACE_ENABLED: AtomicBool = AtomicBool::new(false);
static TRACE_INIT: OnceLock<()> = OnceLock::new();

/// Resolved once per run: true in debug builds, with `--dev`, or with `AGY_QUICKSWAP_DEV`.
pub fn dev_mode() -> bool {
    *DEV_MODE.get_or_init(|| {
        if cfg!(debug_assertions) {
            return true;
        }
        if std::env::args().any(|a| a == "--dev") {
            return true;
        }
        matches!(
            std::env::var("AGY_QUICKSWAP_DEV").ok().as_deref(),
            Some("1" | "true" | "TRUE" | "yes" | "YES")
        )
    })
}

fn ensure_trace_init() {
    TRACE_INIT.get_or_init(|| {
        let env_on = matches!(
            std::env::var("AGY_QUICKSWAP_TRACE").ok().as_deref(),
            Some("1" | "true" | "TRUE" | "yes" | "YES")
        );
        TRACE_ENABLED.store(env_on, Ordering::SeqCst);
    });
}

fn require_dev() -> Result<(), AppError> {
    if !dev_mode() {
        return Err(AppError::InvalidPayload(
            "Dev actions are only available in dev mode.".into(),
        ));
    }
    Ok(())
}

fn data_dir() -> Result<PathBuf, AppError> {
    let base = dirs::data_local_dir()
        .ok_or_else(|| AppError::Io("failed to resolve LOCALAPPDATA".into()))?;
    Ok(base.join("AGY-QuickSwap"))
}

fn log_file_path() -> Result<PathBuf, AppError> {
    Ok(data_dir()?.join("dev-trace.log"))
}

fn append_log_line(line: &str) -> Result<(), AppError> {
    let path = log_file_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() >= MAX_LOG_BYTES {
            let rotated = path.with_extension("log.1");
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(&path, &rotated);
        }
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    writeln!(file, "[{ts}] {line}")?;
    Ok(())
}

/// Allowlisted runtime snapshot — never contains tokens, keys, emails, account names, or personal paths.
#[derive(Debug, Clone, Serialize)]
pub struct RuntimeSnapshot {
    pub version: String,
    pub build_profile: &'static str,
    pub pid: u32,
    pub trace_enabled: bool,
    pub profile_count: usize,
    pub antigravity_running: bool,
    pub theme: settings::ThemeMode,
    pub update_mode: settings::UpdateMode,
    pub tray_left_click: settings::TrayLeftClick,
    pub hotkey_enabled: bool,
    pub start_with_windows: bool,
    pub confirm_before_close: bool,
    pub auto_force_close: bool,
    pub include_cookies: bool,
}

pub fn build_runtime_snapshot_from(
    cfg: &Settings,
    profile_count: usize,
    antigravity_running: bool,
) -> RuntimeSnapshot {
    ensure_trace_init();
    RuntimeSnapshot {
        version: env!("CARGO_PKG_VERSION").to_string(),
        build_profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        pid: std::process::id(),
        trace_enabled: TRACE_ENABLED.load(Ordering::SeqCst),
        profile_count,
        antigravity_running,
        theme: cfg.theme,
        update_mode: cfg.update_mode,
        tray_left_click: cfg.tray_left_click,
        hotkey_enabled: cfg.hotkey_enabled,
        start_with_windows: cfg.start_with_windows,
        confirm_before_close: cfg.confirm_before_close,
        auto_force_close: cfg.auto_force_close,
        include_cookies: cfg.include_cookies,
    }
}

#[tauri::command]
pub fn is_dev_mode() -> bool {
    dev_mode()
}

#[tauri::command]
pub fn dev_get_diagnostics() -> Result<RuntimeSnapshot, AppError> {
    require_dev()?;
    let cfg = settings::default_settings_path()
        .and_then(|p| settings::load_lenient(&p))
        .unwrap_or_default();
    let profile_count = discovery::default_vault_dir()
        .map(|d| Vault::new(d).list_profiles().map(|v| v.len()).unwrap_or(0))
        .unwrap_or(0);
    let ag_running = discovery::resolve_paths(&cfg)
        .map(|p| process::inspect_processes(&p).running)
        .unwrap_or(false);

    Ok(build_runtime_snapshot_from(&cfg, profile_count, ag_running))
}

#[tauri::command]
pub fn dev_set_trace_enabled(enabled: bool) -> Result<bool, AppError> {
    require_dev()?;
    ensure_trace_init();
    TRACE_ENABLED.store(enabled, Ordering::SeqCst);
    let _ = append_log_line(&format!("trace_enabled={enabled}"));
    Ok(enabled)
}

#[tauri::command]
pub fn dev_write_runtime_snapshot() -> Result<RuntimeSnapshot, AppError> {
    require_dev()?;
    let snap = dev_get_diagnostics()?;
    let json = serde_json::to_string(&snap)
        .map_err(|e| AppError::InvalidPayload(e.to_string()))?;
    append_log_line(&format!("runtime_snapshot={json}"))?;
    Ok(snap)
}

#[tauri::command]
pub fn dev_reload_settings(app: AppHandle) -> Result<Settings, AppError> {
    require_dev()?;
    let path = settings::default_settings_path()?;
    let loaded = settings::load_strict(&path)?;
    crate::update::sync_mode_from_settings(&app, loaded.update_mode);
    crate::tray::notify_menu_refresh();
    if TRACE_ENABLED.load(Ordering::SeqCst) {
        let _ = append_log_line("reloaded settings strictly from disk");
    }
    Ok(loaded)
}

#[tauri::command]
pub fn dev_open_data_folder() -> Result<(), AppError> {
    require_dev()?;
    let dir = data_dir()?;
    fs::create_dir_all(&dir)?;
    std::process::Command::new("explorer.exe")
        .arg(&dir)
        .spawn()
        .map_err(|e| AppError::Io(format!("failed to open data folder: {e}")))?;
    Ok(())
}

#[tauri::command]
pub fn dev_open_log_file() -> Result<(), AppError> {
    require_dev()?;
    let path = log_file_path()?;
    if !path.exists() {
        append_log_line("dev trace log initialized")?;
    }
    std::process::Command::new("notepad.exe")
        .arg(&path)
        .spawn()
        .map_err(|e| AppError::Io(format!("failed to open log file: {e}")))?;
    Ok(())
}

#[tauri::command]
pub fn dev_restart_app(app: AppHandle) -> Result<(), AppError> {
    require_dev()?;
    let exe = std::env::current_exe()
        .map_err(|e| AppError::Io(format!("failed to resolve current exe: {e}")))?;
    let mut cmd = std::process::Command::new(exe);
    if !cfg!(debug_assertions) {
        cmd.arg("--dev");
    }
    cmd.spawn()
        .map_err(|e| AppError::Io(format!("failed to restart app: {e}")))?;
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn strict_reload_preserves_existing_file_when_missing_or_malformed() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        assert!(settings::load_strict(&missing).is_err());
        assert!(!missing.exists());

        let malformed = dir.path().join("bad.json");
        fs::write(&malformed, "{not valid json").unwrap();
        assert!(settings::load_strict(&malformed).is_err());
        assert_eq!(fs::read_to_string(&malformed).unwrap(), "{not valid json");
    }

    #[test]
    fn runtime_snapshot_contains_only_allowlisted_fields() {
        let cfg = Settings::default();
        let snap = build_runtime_snapshot_from(&cfg, 3, false);
        let json = serde_json::to_value(&snap).unwrap();
        let obj = json.as_object().unwrap();
        assert_eq!(obj.len(), 14);
        assert!(!obj.contains_key("antigravity_exe_override"));
        assert!(!obj.contains_key("antigravity_appdata_override"));
        assert!(!obj.contains_key("global_hotkey"));
    }
}
