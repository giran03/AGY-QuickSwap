use crate::error::AppError;
use crate::settings::Settings;
use std::ptr;
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread::JoinHandle;
use tauri::AppHandle;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PostThreadMessageW, MSG, WM_HOTKEY, WM_QUIT,
};

const HOTKEY_ID: i32 = 1;

struct HotkeyWorker {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

static WORKER: OnceLock<Mutex<Option<HotkeyWorker>>> = OnceLock::new();

fn worker_lock() -> &'static Mutex<Option<HotkeyWorker>> {
    WORKER.get_or_init(|| Mutex::new(None))
}

/// Parses a hotkey string such as `"Ctrl+Alt+Q"` into Win32 `(modifiers, virtual_key)`.
pub fn parse_hotkey(spec: &str) -> Result<(u32, u32), AppError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(AppError::Settings("global hotkey cannot be empty".into()));
    }

    let mut mods: u32 = 0;
    let mut vk: Option<u32> = None;

    for part in trimmed.split('+') {
        let token = part.trim();
        if token.is_empty() {
            return Err(AppError::Settings(format!(
                "invalid global hotkey format: '{spec}'"
            )));
        }
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" | "meta" => mods |= MOD_WIN,
            _ => {
                if vk.is_some() {
                    return Err(AppError::Settings(format!(
                        "global hotkey '{spec}' must contain only one non-modifier key"
                    )));
                }
                vk = Some(parse_virtual_key(token)?);
            }
        }
    }

    if mods == 0 {
        return Err(AppError::Settings(
            "global hotkey must include at least one modifier (Ctrl, Alt, Shift, or Win)".into(),
        ));
    }
    let key = vk.ok_or_else(|| {
        AppError::Settings(format!("global hotkey '{spec}' is missing a trigger key"))
    })?;

    Ok((mods | MOD_NOREPEAT, key))
}

fn parse_virtual_key(token: &str) -> Result<u32, AppError> {
    let upper = token.to_ascii_uppercase();
    if upper.len() == 1 {
        let b = upper.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Ok(b as u32);
        }
    }
    if let Some(num) = upper.strip_prefix('F') {
        if let Ok(n) = num.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Ok(0x70 + (n - 1));
            }
        }
    }
    let code = match upper.as_str() {
        "SPACE" => 0x20,
        "TAB" => 0x09,
        "ENTER" | "RETURN" => 0x0D,
        "ESC" | "ESCAPE" => 0x1B,
        "BACKSPACE" => 0x08,
        "DELETE" | "DEL" => 0x2E,
        "INSERT" | "INS" => 0x2D,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" | "PGUP" => 0x21,
        "PAGEDOWN" | "PGDN" => 0x22,
        "UP" => 0x26,
        "DOWN" => 0x28,
        "LEFT" => 0x25,
        "RIGHT" => 0x27,
        _ => {
            return Err(AppError::Settings(format!(
                "unsupported global hotkey key: '{token}'"
            )));
        }
    };
    Ok(code)
}

fn stop_worker(slot: &mut Option<HotkeyWorker>) {
    if let Some(mut worker) = slot.take() {
        unsafe {
            PostThreadMessageW(worker.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(join) = worker.join.take() {
            let _ = join.join();
        }
    }
}

/// Registers, updates, or unregisters the global hotkey according to `settings`.
pub fn apply_hotkey_settings(app: &AppHandle, settings: &Settings) -> Result<(), AppError> {
    let parsed = if settings.hotkey_enabled {
        Some(parse_hotkey(&settings.global_hotkey)?)
    } else {
        None
    };

    let mut guard = worker_lock()
        .lock()
        .map_err(|_| AppError::Settings("hotkey lock poisoned".into()))?;

    stop_worker(&mut guard);

    let Some((mods, vk)) = parsed else {
        return Ok(());
    };

    let (tx, rx) = mpsc::sync_channel::<Result<u32, AppError>>(1);
    let app_handle = app.clone();

    let join = std::thread::spawn(move || unsafe {
        let tid = GetCurrentThreadId();
        if RegisterHotKey(ptr::null_mut(), HOTKEY_ID, mods, vk) == 0 {
            let _ = tx.send(Err(AppError::Settings(
                "failed to register global hotkey (it may already be in use)".into(),
            )));
            return;
        }
        let _ = tx.send(Ok(tid));

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_HOTKEY && msg.wParam == HOTKEY_ID as usize {
                crate::tray::open_menu_at_cursor(&app_handle);
            }
        }

        UnregisterHotKey(ptr::null_mut(), HOTKEY_ID);
    });

    match rx.recv() {
        Ok(Ok(thread_id)) => {
            *guard = Some(HotkeyWorker {
                thread_id,
                join: Some(join),
            });
            Ok(())
        }
        Ok(Err(err)) => {
            let _ = join.join();
            Err(err)
        }
        Err(_) => {
            let _ = join.join();
            Err(AppError::Settings(
                "hotkey listener thread exited unexpectedly".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_hotkeys() {
        let (mods, vk) = parse_hotkey("Ctrl+Alt+Q").unwrap();
        assert_eq!(mods, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT);
        assert_eq!(vk, b'Q' as u32);

        let (mods, vk) = parse_hotkey("Ctrl+Shift+F12").unwrap();
        assert_eq!(mods, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT);
        assert_eq!(vk, 0x7B);
    }

    #[test]
    fn rejects_invalid_hotkeys() {
        assert!(parse_hotkey("").is_err());
        assert!(parse_hotkey("Q").is_err());
        assert!(parse_hotkey("Ctrl+Alt").is_err());
        assert!(parse_hotkey("Ctrl+A+B").is_err());
    }
}
