use crate::error::AppError;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "AGY-QuickSwap";

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct HkeyGuard(HKEY);

impl Drop for HkeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

/// Enables or disables launching AGY-QuickSwap minimized at Windows sign-in via HKCU Run.
pub fn set_start_with_windows(enabled: bool) -> Result<(), AppError> {
    let subkey = to_wide_null(RUN_KEY_PATH);
    let value_name = to_wide_null(VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();

    if enabled {
        let exe = std::env::current_exe().map_err(|e| {
            AppError::Settings(format!("failed to resolve current executable path: {e}"))
        })?;
        let command = format!("\"{}\" --minimized", exe.display());
        let data = to_wide_null(&command);

        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(AppError::Settings(format!(
                "failed to open HKCU Run registry key (win32 error {status})"
            )));
        }
        let _guard = HkeyGuard(hkey);

        let byte_len = (data.len() * std::mem::size_of::<u16>()) as u32;
        let status = unsafe {
            RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                byte_len,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(AppError::Settings(format!(
                "failed to write HKCU Run value (win32 error {status})"
            )));
        }
        Ok(())
    } else {
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
            return Ok(());
        }
        if status != ERROR_SUCCESS {
            return Err(AppError::Settings(format!(
                "failed to open HKCU Run registry key (win32 error {status})"
            )));
        }
        let _guard = HkeyGuard(hkey);

        let status = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
        if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND
        {
            Ok(())
        } else {
            Err(AppError::Settings(format!(
                "failed to delete HKCU Run value (win32 error {status})"
            )))
        }
    }
}

/// Checks whether the `AGY-QuickSwap` entry exists in HKCU `Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn is_start_with_windows_enabled() -> bool {
    let subkey = to_wide_null(RUN_KEY_PATH);
    let value_name = to_wide_null(VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();

    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    let _guard = HkeyGuard(hkey);

    let mut reg_type: u32 = 0;
    let mut byte_len: u32 = 0;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            std::ptr::null_mut(),
            &mut byte_len,
        )
    };
    status == ERROR_SUCCESS && reg_type == REG_SZ && byte_len > 2
}
