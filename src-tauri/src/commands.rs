#[path = "core/dialogs.rs"]
mod dialogs;

use crate::core::credentials::WinCredentialStore;
use crate::core::discovery::{default_vault_dir, resolve_paths};
use crate::core::process::{self, AntigravityProcessStatus};
use crate::core::snapshot::AuthSnapshot;
use crate::core::startup;
use crate::core::vault::{ImportSummary, ProfileMeta, Vault};
use crate::error::AppError;
use crate::settings::{self, Settings};
use serde::Serialize;
use std::path::Path;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LiveAccountStatus {
    pub signed_in: bool,
    pub masked_email: Option<String>,
    pub token_hash: Option<String>,
    pub active_profile_id: Option<String>,
}

fn load_current_settings() -> Result<Settings, AppError> {
    let path = settings::default_settings_path()?;
    settings::load_lenient(&path)
}

fn open_vault() -> Result<Vault, AppError> {
    Ok(Vault::new(default_vault_dir()?))
}

#[tauri::command]
pub fn get_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
pub fn get_settings() -> Result<Settings, AppError> {
    load_current_settings()
}

#[tauri::command]
pub fn save_settings(app: AppHandle, new_settings: Settings) -> Result<Settings, AppError> {
    startup::set_start_with_windows(new_settings.start_with_windows)?;
    crate::tray::hotkey::apply_hotkey_settings(&app, &new_settings)?;
    let path = settings::default_settings_path()?;
    settings::save(&path, &new_settings)?;
    crate::update::sync_mode_from_settings(&app, new_settings.update_mode);
    crate::tray::notify_menu_refresh();
    Ok(new_settings)
}

#[tauri::command]
pub fn list_profiles() -> Result<Vec<ProfileMeta>, AppError> {
    open_vault()?.list_profiles()
}

#[tauri::command]
pub fn get_active_profile_id() -> Result<Option<String>, AppError> {
    let cfg = load_current_settings()?;
    let paths = resolve_paths(&cfg)?;
    let creds = WinCredentialStore;
    open_vault()?.detect_active_profile(&paths, &creds)
}

#[tauri::command]
pub fn get_live_account_status() -> Result<LiveAccountStatus, AppError> {
    let cfg = load_current_settings()?;
    let paths = resolve_paths(&cfg)?;
    let creds = WinCredentialStore;
    let live = AuthSnapshot::probe_live(&paths, &creds)?;
    let active_profile_id = open_vault()?.detect_active_profile(&paths, &creds)?;
    Ok(LiveAccountStatus {
        signed_in: live.is_some(),
        masked_email: live.as_ref().map(|s| s.masked_email.clone()),
        token_hash: live.map(|s| s.fingerprint),
        active_profile_id,
    })
}

#[tauri::command]
pub fn get_antigravity_status() -> Result<AntigravityProcessStatus, AppError> {
    let cfg = load_current_settings()?;
    let paths = resolve_paths(&cfg)?;
    Ok(process::inspect_processes(&paths))
}

#[tauri::command]
pub fn capture_current_account(
    app: AppHandle,
    label: String,
    color: String,
) -> Result<ProfileMeta, AppError> {
    let cfg = load_current_settings()?;
    let paths = resolve_paths(&cfg)?;
    let creds = WinCredentialStore;
    let meta = open_vault()?.capture_current_with_options(
        &paths,
        &creds,
        label,
        color,
        cfg.include_cookies,
    )?;
    crate::tray::notify_menu_refresh();
    let _ = app.emit("vault-changed", ());
    Ok(meta)
}

#[tauri::command]
pub fn rename_profile(
    id: String,
    label: String,
    color: Option<String>,
) -> Result<ProfileMeta, AppError> {
    let meta = open_vault()?.rename_profile(&id, label, color)?;
    crate::tray::notify_menu_refresh();
    Ok(meta)
}

#[tauri::command]
pub fn delete_profile(id: String) -> Result<(), AppError> {
    open_vault()?.delete_profile(&id)?;
    crate::tray::notify_menu_refresh();
    Ok(())
}

#[tauri::command]
pub fn pin_profile(app: AppHandle, id: String, pinned: bool) -> Result<ProfileMeta, AppError> {
    let meta = open_vault()?.pin_profile(&id, pinned)?;
    crate::tray::notify_menu_refresh();
    let _ = app.emit("vault-changed", ());
    Ok(meta)
}

#[tauri::command]
pub fn reorder_profiles(
    app: AppHandle,
    ordered_ids: Vec<String>,
) -> Result<Vec<ProfileMeta>, AppError> {
    let list = open_vault()?.reorder_profiles(&ordered_ids)?;
    crate::tray::notify_menu_refresh();
    let _ = app.emit("vault-changed", ());
    Ok(list)
}

#[tauri::command]
pub fn prepare_add_account(app: AppHandle, force: Option<bool>) -> Result<(), AppError> {
    let cfg = load_current_settings()?;
    let paths = resolve_paths(&cfg)?;
    let creds = WinCredentialStore;

    if process::inspect_processes(&paths).running {
        process::close_or_force(
            &paths,
            cfg.graceful_close_timeout_ms,
            force.unwrap_or(false),
            cfg.auto_force_close,
        )?;
    }

    AuthSnapshot::clear_active_auth(&paths, &creds, cfg.include_cookies)?;
    process::relaunch(&paths)?;
    crate::tray::notify_menu_refresh();
    let _ = app.emit("vault-changed", ());
    Ok(())
}

#[tauri::command]
pub fn swap_account(
    app: AppHandle,
    id: String,
    force_close: bool,
) -> Result<ProfileMeta, AppError> {
    let cfg = load_current_settings()?;
    let paths = resolve_paths(&cfg)?;
    let creds = WinCredentialStore;

    process::close_or_force(
        &paths,
        cfg.graceful_close_timeout_ms,
        force_close,
        cfg.auto_force_close,
    )?;

    let updated =
        open_vault()?.swap_to_profile_with_options(&id, &paths, &creds, cfg.include_cookies)?;
    if cfg.auto_relaunch {
        process::relaunch(&paths)?;
    }
    crate::tray::notify_menu_refresh();
    let _ = app.emit("vault-changed", ());
    Ok(updated)
}

#[tauri::command]
pub fn rollback_last_swap(force_close: bool) -> Result<(), AppError> {
    let cfg = load_current_settings()?;
    let paths = resolve_paths(&cfg)?;
    let creds = WinCredentialStore;

    process::close_or_force(
        &paths,
        cfg.graceful_close_timeout_ms,
        force_close,
        cfg.auto_force_close,
    )?;

    open_vault()?.rollback_last_swap(&paths, &creds)?;
    if cfg.auto_relaunch {
        process::relaunch(&paths)?;
    }
    crate::tray::notify_menu_refresh();
    Ok(())
}

#[tauri::command]
pub fn has_rollback() -> Result<bool, AppError> {
    Ok(open_vault()?.has_rollback())
}

#[tauri::command]
pub fn pick_export_vault_path() -> Result<Option<String>, AppError> {
    dialogs::pick_export_vault_path()
}

#[tauri::command]
pub fn pick_import_vault_path() -> Result<Option<String>, AppError> {
    dialogs::pick_import_vault_path()
}

#[tauri::command]
pub fn export_vault(password: String, dest_path: String) -> Result<usize, AppError> {
    open_vault()?.export_encrypted(&password, Path::new(&dest_path))
}

#[tauri::command]
pub fn import_vault(
    app: AppHandle,
    password: String,
    src_path: String,
) -> Result<ImportSummary, AppError> {
    let summary = open_vault()?.import_encrypted(&password, Path::new(&src_path))?;
    crate::tray::notify_menu_refresh();
    let _ = app.emit("vault-changed", ());
    Ok(summary)
}
