pub mod hotkey;
pub mod win32_menu;

use crate::core::credentials::WinCredentialStore;
use crate::core::discovery::{default_vault_dir, resolve_paths};
use crate::core::process;
use crate::core::snapshot::AuthSnapshot;
use crate::core::vault::Vault;
use crate::error::AppError;
use crate::settings::{self, TrayLeftClick};
use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Position, Size};
use win32_menu::{parse_hex_rgb, MenuAction, MenuRow, MenuSnapshot, RectPx};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Serialize)]
struct SwapNeedsForcePayload {
    id: String,
    pids: Vec<u32>,
}

#[derive(Clone, Serialize)]
struct TraySwapConfirmPayload {
    target_id: String,
    target_label: String,
    unsaved_email: Option<String>,
    antigravity_running: bool,
}

pub fn notify_menu_refresh() {
    win32_menu::notify_refresh();
}

fn rect_from_tray(rect: &tauri::Rect) -> Option<RectPx> {
    let (x, y) = match rect.position {
        Position::Physical(PhysicalPosition { x, y }) => (x, y),
        Position::Logical(p) => (p.x.round() as i32, p.y.round() as i32),
    };
    let (w, h) = match rect.size {
        Size::Physical(PhysicalSize { width, height }) => (width as i32, height as i32),
        Size::Logical(s) => (s.width.round() as i32, s.height.round() as i32),
    };
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(RectPx {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    })
}

fn show_main_window(app: &AppHandle, emit_event: Option<&str>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    if let Some(evt) = emit_event {
        let _ = app.emit(evt, ());
    }
}

fn build_menu_snapshot() -> MenuSnapshot {
    let cfg = settings::default_settings_path()
        .and_then(|p| settings::load_lenient(&p))
        .unwrap_or_default();

    let paths = resolve_paths(&cfg).ok();
    let creds = WinCredentialStore;
    let running = paths
        .as_ref()
        .map(|p| process::inspect_processes(p).running)
        .unwrap_or(false);

    let vault = default_vault_dir().map(Vault::new).ok();
    let profiles = vault
        .as_ref()
        .and_then(|v| v.list_profiles().ok())
        .unwrap_or_default();
    let active_id = match (vault.as_ref(), paths.as_ref()) {
        (Some(v), Some(p)) => v.detect_active_profile(p, &creds).ok().flatten(),
        _ => None,
    };

    let mut rows = Vec::new();
    rows.push(MenuRow::Header {
        title: "AGY-QuickSwap".into(),
        status_text: if running {
            "Antigravity running".into()
        } else {
            "Antigravity idle".into()
        },
        running,
    });
    rows.push(MenuRow::Divider);

    if profiles.is_empty() {
        rows.push(MenuRow::DisabledHint("No saved accounts yet".into()));
    } else {
        for p in profiles {
            let active = active_id.as_deref() == Some(p.id.as_str());
            rows.push(MenuRow::Profile {
                id: p.id,
                label: p.label,
                hint: p.masked_email,
                color_rgb: parse_hex_rgb(&p.color),
                active,
                pinned: p.pinned,
            });
        }
    }

    rows.push(MenuRow::Divider);
    rows.push(MenuRow::Action {
        label: "Capture Current Account...".into(),
        action: MenuAction::CaptureCurrent,
        danger: false,
    });
    rows.push(MenuRow::Action {
        label: "Open Manager".into(),
        action: MenuAction::OpenManager,
        danger: false,
    });
    rows.push(MenuRow::Action {
        label: "Settings".into(),
        action: MenuAction::OpenSettings,
        danger: false,
    });
    rows.push(MenuRow::Divider);
    rows.push(MenuRow::Action {
        label: "Quit".into(),
        action: MenuAction::Quit,
        danger: true,
    });

    MenuSnapshot {
        theme: cfg.theme,
        rows,
    }
}

fn set_tray_tooltip(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_tooltip(Some(text));
    }
}

fn show_toast_notification(title: String, body: String) {
    std::thread::spawn(move || {
        let esc = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('\'', "&apos;")
                .replace('"', "&quot;")
        };
        let xml = format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
            esc(&title),
            esc(&body)
        );
        let script = format!(
            r#"
$ErrorActionPreference = 'SilentlyContinue'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$doc = New-Object Windows.Data.Xml.Dom.XmlDocument
$doc.LoadXml('{}')
$toast = [Windows.UI.Notifications.ToastNotification]::new($doc)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('com.agy.quickswap').Show($toast)
"#,
            xml.replace('\'', "''")
        );
        let _ = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    });
}

fn handle_tray_swap(app: &AppHandle, id: String) {
    let Ok(cfg_path) = settings::default_settings_path() else {
        return;
    };
    let cfg = settings::load_lenient(&cfg_path).unwrap_or_default();
    let Ok(paths) = resolve_paths(&cfg) else {
        return;
    };
    let Ok(vault_dir) = default_vault_dir() else {
        return;
    };

    let vault = Vault::new(vault_dir);
    let creds = WinCredentialStore;
    let target_label = vault
        .list_profiles()
        .ok()
        .and_then(|list| list.into_iter().find(|p| p.id == id).map(|p| p.label))
        .unwrap_or_else(|| "account".to_string());

    let is_running = process::inspect_processes(&paths).running;
    let live = AuthSnapshot::probe_live(&paths, &creds).ok().flatten();
    let active_id = vault.detect_active_profile(&paths, &creds).ok().flatten();
    let unsaved_email = if live.is_some() && active_id.is_none() {
        live.map(|l| l.masked_email)
    } else {
        None
    };

    if (cfg.confirm_before_close && is_running) || unsaved_email.is_some() {
        show_main_window(app, None);
        let _ = app.emit(
            "tray-swap-confirm",
            TraySwapConfirmPayload {
                target_id: id,
                target_label,
                unsaved_email,
                antigravity_running: is_running,
            },
        );
        return;
    }

    if is_running {
        set_tray_tooltip(app, "AGY-QuickSwap — Closing Antigravity…");
    }

    match process::close_or_force(
        &paths,
        cfg.graceful_close_timeout_ms,
        false,
        cfg.auto_force_close,
    ) {
        Ok(()) => {
            set_tray_tooltip(app, &format!("AGY-QuickSwap — Applying {target_label}…"));
            if vault
                .swap_to_profile_with_options(&id, &paths, &creds, cfg.include_cookies)
                .is_ok()
            {
                if cfg.auto_relaunch {
                    set_tray_tooltip(app, "AGY-QuickSwap — Relaunching Antigravity…");
                    let _ = process::relaunch(&paths);
                }
                set_tray_tooltip(app, &format!("AGY-QuickSwap — Switched to {target_label}"));
                let _ = app.emit("tray://state-changed", ());
                let _ = app.emit("vault-changed", ());
                show_toast_notification(
                    "AGY-QuickSwap".into(),
                    format!("Switched to {target_label}"),
                );
            } else {
                set_tray_tooltip(app, "AGY-QuickSwap");
                show_main_window(app, None);
            }
        }
        Err(AppError::ProcessStillRunning { pids }) => {
            set_tray_tooltip(app, "AGY-QuickSwap");
            show_main_window(app, None);
            let _ = app.emit("tray://swap-needs-force", SwapNeedsForcePayload { id, pids });
        }
        Err(_) => {
            set_tray_tooltip(app, "AGY-QuickSwap");
            show_main_window(app, None);
        }
    }
}

fn open_menu_with_anchor(
    app: &AppHandle,
    provider: &Arc<dyn Fn() -> MenuSnapshot + Send + Sync>,
    anchor: Option<RectPx>,
) {
    let app_clone = app.clone();
    let prov = Arc::clone(provider);
    win32_menu::show_menu(anchor, prov, move |action| match action {
        MenuAction::SwapProfile(id) => {
            std::thread::spawn(move || handle_tray_swap(&app_clone, id));
        }
        MenuAction::CaptureCurrent => {
            show_main_window(&app_clone, Some("tray://open-capture"));
        }
        MenuAction::OpenManager => {
            show_main_window(&app_clone, None);
        }
        MenuAction::OpenSettings => {
            show_main_window(&app_clone, Some("tray://open-settings"));
        }
        MenuAction::Quit => {
            app_clone.exit(0);
        }
    });
}

/// Opens the quick-swap tray menu at the current mouse cursor position (e.g. from global hotkey).
pub fn open_menu_at_cursor(app: &AppHandle) {
    let provider: Arc<dyn Fn() -> MenuSnapshot + Send + Sync> = Arc::new(build_menu_snapshot);
    open_menu_with_anchor(app, &provider, None);
}

pub fn setup_tray(app: &App) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id("main-tray").tooltip("AGY-QuickSwap");
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let provider: Arc<dyn Fn() -> MenuSnapshot + Send + Sync> = Arc::new(build_menu_snapshot);
    builder
        .on_tray_icon_event(move |tray, event| {
            if let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                let app = tray.app_handle().clone();
                match button {
                    MouseButton::Left => {
                        let left_action = settings::default_settings_path()
                            .and_then(|p| settings::load_lenient(&p))
                            .map(|s| s.tray_left_click)
                            .unwrap_or_default();
                        match left_action {
                            TrayLeftClick::Menu => {
                                open_menu_with_anchor(&app, &provider, rect_from_tray(&rect));
                            }
                            TrayLeftClick::Manager => {
                                show_main_window(&app, None);
                            }
                        }
                    }
                    MouseButton::Right => {
                        open_menu_with_anchor(&app, &provider, rect_from_tray(&rect));
                    }
                    _ => {}
                }
            }
        })
        .build(app)?;

    Ok(())
}
