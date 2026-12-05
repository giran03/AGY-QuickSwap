use crate::core::discovery::AntigravityPaths;
use crate::error::AppError;
use serde::Serialize;
use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};

const CREATE_DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AntigravityProcessStatus {
    pub running: bool,
    pub main_pids: Vec<u32>,
    pub language_server_pids: Vec<u32>,
}

impl AntigravityProcessStatus {
    pub fn all_pids(&self) -> Vec<u32> {
        let mut all = self.main_pids.clone();
        all.extend_from_slice(&self.language_server_pids);
        all
    }
}

fn path_starts_with_ci(path: &Path, dir: &Path) -> bool {
    let p_norm = path.to_string_lossy().to_lowercase();
    let d_norm = dir.to_string_lossy().to_lowercase();
    p_norm.starts_with(&d_norm)
}

fn query_process_image(pid: u32) -> Option<PathBuf> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || len == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

/// Enumerates running `Antigravity.exe` and Antigravity-owned `language_server.exe` processes.
pub fn inspect_processes(paths: &AntigravityPaths) -> AntigravityProcessStatus {
    let mut main_pids = Vec::new();
    let mut language_server_pids = Vec::new();

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return AntigravityProcessStatus {
            running: false,
            main_pids,
            language_server_pids,
        };
    }

    let install_dir = paths.install_dir();
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

    if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
        loop {
            let name_len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe_name = String::from_utf16_lossy(&entry.szExeFile[..name_len]).to_lowercase();

            if exe_name == "antigravity.exe" || exe_name == "language_server.exe" {
                let matches_dir = match (install_dir, query_process_image(entry.th32ProcessID)) {
                    (Some(dir), Some(img)) => path_starts_with_ci(&img, dir),
                    // If we cannot query image path (e.g. elevated), fall back to name match for Antigravity.exe
                    (_, None) => exe_name == "antigravity.exe",
                    _ => false,
                };
                if matches_dir {
                    if exe_name == "antigravity.exe" {
                        main_pids.push(entry.th32ProcessID);
                    } else {
                        language_server_pids.push(entry.th32ProcessID);
                    }
                }
            }

            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                break;
            }
        }
    }

    unsafe {
        CloseHandle(snapshot);
    }

    let running = !main_pids.is_empty() || !language_server_pids.is_empty();
    AntigravityProcessStatus {
        running,
        main_pids,
        language_server_pids,
    }
}

struct CloseContext {
    pids: HashSet<u32>,
}

unsafe extern "system" fn enum_windows_close(hwnd: HWND, lparam: LPARAM) -> i32 {
    let ctx = &*(lparam as *const CloseContext);
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if ctx.pids.contains(&pid) {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    1
}

fn db_journal_present(paths: &AntigravityPaths) -> bool {
    let db = paths.state_db_path();
    let journal = db.with_file_name("state.vscdb-journal");
    let wal = db.with_file_name("state.vscdb-wal");
    journal.exists() || wal.exists()
}

/// Posts `WM_CLOSE` to Antigravity windows and waits for processes and DB journal to clear.
pub fn close_gracefully(paths: &AntigravityPaths, timeout_ms: u64) -> Result<(), AppError> {
    let status = inspect_processes(paths);
    if !status.running && !db_journal_present(paths) {
        return Ok(());
    }

    if !status.main_pids.is_empty() {
        let ctx = CloseContext {
            pids: status.main_pids.into_iter().collect(),
        };
        unsafe {
            EnumWindows(
                Some(enum_windows_close),
                (&ctx as *const CloseContext) as LPARAM,
            );
        }
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let current = inspect_processes(paths);
        if !current.running && !db_journal_present(paths) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(AppError::ProcessStillRunning {
                pids: current.all_pids(),
            });
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Closes Antigravity gracefully, optionally falling back to `force_terminate` on timeout.
pub fn close_or_force(
    paths: &AntigravityPaths,
    timeout_ms: u64,
    force_now: bool,
    auto_force_on_timeout: bool,
) -> Result<(), AppError> {
    if force_now {
        return force_terminate(paths);
    }
    match close_gracefully(paths, timeout_ms) {
        Ok(()) => Ok(()),
        Err(AppError::ProcessStillRunning { .. }) if auto_force_on_timeout => {
            force_terminate(paths)
        }
        Err(e) => Err(e),
    }
}

/// Explicitly terminates Antigravity processes after user confirmation.
pub fn force_terminate(paths: &AntigravityPaths) -> Result<(), AppError> {
    let status = inspect_processes(paths);
    for pid in status.all_pids() {
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if !handle.is_null() {
            unsafe {
                TerminateProcess(handle, 1);
                CloseHandle(handle);
            }
        }
    }

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let current = inspect_processes(paths);
        if !current.running && !db_journal_present(paths) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(AppError::ProcessStillRunning {
                pids: current.all_pids(),
            });
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Spawns `Antigravity.exe` detached from the current process tree.
pub fn relaunch(paths: &AntigravityPaths) -> Result<(), AppError> {
    if !paths.exe_path.exists() {
        return Err(AppError::AntigravityNotFound(
            paths.exe_path.display().to_string(),
        ));
    }
    Command::new(&paths.exe_path)
        .creation_flags(CREATE_DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|e| AppError::Io(format!("failed to relaunch Antigravity: {e}")))?;
    Ok(())
}
