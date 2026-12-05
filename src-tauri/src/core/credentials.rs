use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::ptr;
use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

/// Generic Windows Credential Manager entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenericCredential {
    pub user_name: Option<String>,
    pub blob: Vec<u8>,
}

/// Abstraction over Windows Credential Manager so unit tests never touch live credentials.
pub trait CredentialStore {
    fn read(&self, target: &str) -> Result<Option<GenericCredential>, AppError>;
    fn write(&self, target: &str, cred: &GenericCredential) -> Result<(), AppError>;
    fn delete(&self, target: &str) -> Result<(), AppError>;
}

pub struct WinCredentialStore;

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn from_wide_ptr(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    Some(String::from_utf16_lossy(slice))
}

impl CredentialStore for WinCredentialStore {
    fn read(&self, target: &str) -> Result<Option<GenericCredential>, AppError> {
        let target_w = to_wide_null(target);
        let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();

        let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                return Ok(None);
            }
            return Err(AppError::Io(format!("CredReadW failed: {err}")));
        }

        let cred = unsafe { &*cred_ptr };
        let user_name = unsafe { from_wide_ptr(cred.UserName) };
        let blob = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
            }
            .to_vec()
        };

        unsafe {
            CredFree(cred_ptr.cast());
        }

        Ok(Some(GenericCredential { user_name, blob }))
    }

    fn write(&self, target: &str, cred: &GenericCredential) -> Result<(), AppError> {
        let mut target_w = to_wide_null(target);
        let mut user_w = cred.user_name.as_deref().map(to_wide_null);
        let mut blob = cred.blob.clone();

        let win_cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: target_w.as_mut_ptr(),
            Comment: ptr::null_mut(),
            LastWritten: windows_sys::Win32::Foundation::FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            },
            CredentialBlobSize: u32::try_from(blob.len())
                .map_err(|_| AppError::InvalidPayload("credential blob too large".into()))?,
            CredentialBlob: if blob.is_empty() {
                ptr::null_mut()
            } else {
                blob.as_mut_ptr()
            },
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: ptr::null_mut(),
            TargetAlias: ptr::null_mut(),
            UserName: user_w
                .as_mut()
                .map_or(ptr::null_mut(), |v| v.as_mut_ptr()),
        };

        let ok = unsafe { CredWriteW(&win_cred, 0) };
        if ok == 0 {
            return Err(AppError::Io(format!(
                "CredWriteW failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    fn delete(&self, target: &str) -> Result<(), AppError> {
        let target_w = to_wide_null(target);
        let ok = unsafe { CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                return Ok(());
            }
            return Err(AppError::Io(format!("CredDeleteW failed: {err}")));
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod test_store {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct MemoryCredentialStore {
        entries: Mutex<HashMap<String, GenericCredential>>,
    }

    impl CredentialStore for MemoryCredentialStore {
        fn read(&self, target: &str) -> Result<Option<GenericCredential>, AppError> {
            Ok(self.entries.lock().unwrap().get(target).cloned())
        }

        fn write(&self, target: &str, cred: &GenericCredential) -> Result<(), AppError> {
            self.entries
                .lock()
                .unwrap()
                .insert(target.to_string(), cred.clone());
            Ok(())
        }

        fn delete(&self, target: &str) -> Result<(), AppError> {
            self.entries.lock().unwrap().remove(target);
            Ok(())
        }
    }
}
