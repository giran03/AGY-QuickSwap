pub mod commands;
pub mod core;
pub mod dev;
pub mod error;
pub mod settings;
pub mod tray;
pub mod update;

use tauri::{Manager, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();
    if update::is_configured() {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    builder
        .setup(|app| {
            tray::setup_tray(app)?;
            update::init_updater(app.handle());

            if let Ok(cfg) = settings::default_settings_path().and_then(|p| settings::load_lenient(&p)) {
                let _ = tray::hotkey::apply_hotkey_settings(app.handle(), &cfg);
            }

            if std::env::args().any(|a| a == "--minimized") {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    let close_to_tray = settings::default_settings_path()
                        .and_then(|p| settings::load_lenient(&p))
                        .map(|s| s.close_to_tray)
                        .unwrap_or(true);
                    if close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_version,
            commands::get_settings,
            commands::save_settings,
            commands::list_profiles,
            commands::get_active_profile_id,
            commands::get_live_account_status,
            commands::get_antigravity_status,
            commands::capture_current_account,
            commands::rename_profile,
            commands::delete_profile,
            commands::pin_profile,
            commands::reorder_profiles,
            commands::prepare_add_account,
            commands::swap_account,
            commands::rollback_last_swap,
            commands::has_rollback,
            commands::pick_export_vault_path,
            commands::pick_import_vault_path,
            commands::export_vault,
            commands::import_vault,
            update::get_update_state,
            update::check_for_updates,
            update::download_and_install_update,
            update::restart_to_update,
            update::dismiss_whats_new,
            update::dev_preview_update,
            dev::is_dev_mode,
            dev::dev_get_diagnostics,
            dev::dev_set_trace_enabled,
            dev::dev_write_runtime_snapshot,
            dev::dev_reload_settings,
            dev::dev_open_data_folder,
            dev::dev_open_log_file,
            dev::dev_restart_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AGY-QuickSwap");
}

#[cfg(test)]
mod tests {
    use crate::commands::get_app_version;

    #[test]
    fn returns_aligned_package_version() {
        assert_eq!(get_app_version(), "0.1.0");
    }
}
