use crate::error::AppError;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use pbkdf2::pbkdf2_hmac;
use serde::{Deserialize, Serialize};
use sha2_10::Sha256;

pub const EXPORT_FORMAT_VERSION: u32 = 1;
pub const PBKDF2_ITERATIONS: u32 = 100_000;
const KDF_NAME: &str = "pbkdf2-sha256";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
const MAX_ITERATIONS: u32 = 10_000_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedVaultEnvelope {
    pub version: u32,
    pub kdf: String,
    pub iterations: u32,
    pub salt_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

/// Encrypts `plaintext` with AES-256-GCM using a PBKDF2-HMAC-SHA256 derived key.
pub fn encrypt_payload(password: &str, plaintext: &[u8]) -> Result<Vec<u8>, AppError> {
    if password.is_empty() {
        return Err(AppError::InvalidPayload(
            "export password cannot be empty".into(),
        ));
    }

    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut salt)
        .map_err(|e| AppError::Crypto(format!("failed to generate random salt: {e}")))?;
    getrandom::getrandom(&mut nonce_bytes)
        .map_err(|e| AppError::Crypto(format!("failed to generate random nonce: {e}")))?;

    let mut key = [0u8; KEY_LEN];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, PBKDF2_ITERATIONS, &mut key);

    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| AppError::Crypto(format!("failed to initialize AES-256-GCM: {e}")))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|e| AppError::Crypto(format!("encryption failed: {e}")))?;

    let envelope = EncryptedVaultEnvelope {
        version: EXPORT_FORMAT_VERSION,
        kdf: KDF_NAME.to_string(),
        iterations: PBKDF2_ITERATIONS,
        salt_b64: B64.encode(salt),
        nonce_b64: B64.encode(nonce_bytes),
        ciphertext_b64: B64.encode(ciphertext),
    };

    serde_json::to_vec_pretty(&envelope)
        .map_err(|e| AppError::InvalidPayload(format!("failed to serialize export envelope: {e}")))
}

/// Decrypts an `EncryptedVaultEnvelope` JSON blob using `password`.
pub fn decrypt_payload(password: &str, envelope_bytes: &[u8]) -> Result<Vec<u8>, AppError> {
    if password.is_empty() {
        return Err(AppError::InvalidPayload(
            "import password cannot be empty".into(),
        ));
    }

    let envelope: EncryptedVaultEnvelope = serde_json::from_slice(envelope_bytes)
        .map_err(|e| AppError::InvalidPayload(format!("invalid .agyswap file format: {e}")))?;

    if envelope.version != EXPORT_FORMAT_VERSION {
        return Err(AppError::InvalidPayload(format!(
            "unsupported .agyswap version: {}",
            envelope.version
        )));
    }
    if envelope.kdf != KDF_NAME {
        return Err(AppError::InvalidPayload(format!(
            "unsupported KDF algorithm: {}",
            envelope.kdf
        )));
    }
    if envelope.iterations == 0 || envelope.iterations > MAX_ITERATIONS {
        return Err(AppError::InvalidPayload(format!(
            "invalid PBKDF2 iteration count: {}",
            envelope.iterations
        )));
    }

    let salt = B64
        .decode(&envelope.salt_b64)
        .map_err(|e| AppError::InvalidPayload(format!("invalid salt base64: {e}")))?;
    let nonce_bytes = B64
        .decode(&envelope.nonce_b64)
        .map_err(|e| AppError::InvalidPayload(format!("invalid nonce base64: {e}")))?;
    if nonce_bytes.len() != NONCE_LEN {
        return Err(AppError::InvalidPayload(
            "invalid AES-GCM nonce length".into(),
        ));
    }
    let ciphertext = B64
        .decode(&envelope.ciphertext_b64)
        .map_err(|e| AppError::InvalidPayload(format!("invalid ciphertext base64: {e}")))?;

    let mut key = [0u8; KEY_LEN];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, envelope.iterations, &mut key);

    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| AppError::Crypto(format!("failed to initialize AES-256-GCM: {e}")))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    cipher.decrypt(nonce, ciphertext.as_ref()).map_err(|_| {
        AppError::Crypto("decryption failed: wrong password or corrupted .agyswap file".into())
    })
}
