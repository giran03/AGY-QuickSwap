use crate::error::AppError;
use std::ptr;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

/// Encrypts `plaintext` with user-scoped Windows DPAPI.
pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plaintext.len())
            .map_err(|_| AppError::Crypto("plaintext exceeds u32::MAX".into()))?,
        pbData: plaintext.as_ptr().cast_mut(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &mut in_blob,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err(AppError::Crypto(format!(
            "CryptProtectData failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    let result = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }
        .to_vec();
    unsafe {
        LocalFree(out_blob.pbData.cast());
    }
    Ok(result)
}

/// Decrypts user-scoped Windows DPAPI `ciphertext`.
pub fn unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, AppError> {
    if ciphertext.is_empty() {
        return Err(AppError::Crypto("empty DPAPI ciphertext".into()));
    }

    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(ciphertext.len())
            .map_err(|_| AppError::Crypto("ciphertext exceeds u32::MAX".into()))?,
        pbData: ciphertext.as_ptr().cast_mut(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &mut in_blob,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err(AppError::Crypto(format!(
            "CryptUnprotectData failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    let result = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }
        .to_vec();
    unsafe {
        LocalFree(out_blob.pbData.cast());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip_and_tamper_rejection() {
        let secret = b"{\"token\":\"sample-secret-payload\"}";
        let mut encrypted = protect(secret).unwrap();
        assert_ne!(encrypted, secret);

        let decrypted = unprotect(&encrypted).unwrap();
        assert_eq!(decrypted, secret);

        let last = encrypted.len() - 1;
        encrypted[last] ^= 0xFF;
        assert!(unprotect(&encrypted).is_err());
    }
}
