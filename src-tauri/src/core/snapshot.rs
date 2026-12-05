use crate::core::credentials::{CredentialStore, GenericCredential};
use crate::core::discovery::AntigravityPaths;
use crate::error::{atomic_write, AppError};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const STATE_DB_KEYS: [&str; 5] = [
    "antigravityAuthStatus",
    "antigravityUnifiedStateSync.oauthToken",
    "antigravityUnifiedStateSync.userStatus",
    "antigravityUnifiedStateSync.modelCredits",
    "antigravity.profileUrl",
];

pub const APP_STORAGE_KEYS: [&str; 4] = [
    "agy.onboarding.lastLoginUsername",
    "agy.onboarding.lastLoginIsGcpTos",
    "jetski.onboarding.lastLoginUsername",
    "jetski.onboarding.lastLoginIsGcpTos",
];

pub const CREDENTIAL_TARGET: &str = "gemini:antigravity";
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthSnapshot {
    pub schema_version: u32,
    pub state_db: BTreeMap<String, Option<String>>,
    pub app_storage: BTreeMap<String, Option<serde_json::Value>>,
    pub credential: Option<GenericCredential>,
    pub credential_user_scope: Option<Vec<u8>>,
    #[serde(default)]
    pub cookies_b64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotIdentity {
    pub fingerprint: String,
    pub masked_email: String,
    pub display_name: Option<String>,
}

fn cookies_path(paths: &AntigravityPaths) -> PathBuf {
    paths.appdata_dir.join("Network").join("Cookies")
}

/// Masks an email address for non-secret UI display (e.g. `alice@example.com` -> `a***@example.com`).
pub fn mask_email(email: &str) -> String {
    let trimmed = email.trim();
    let Some((local, domain)) = trimmed.split_once('@') else {
        return "***".to_string();
    };
    let first = local.chars().next().map(|c| c.to_string()).unwrap_or_default();
    format!("{first}***@{domain}")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

impl AuthSnapshot {
    /// Validates required Strategy A fields and computes the non-secret account fingerprint.
    pub fn validate(&self) -> Result<SnapshotIdentity, AppError> {
        if self.schema_version != SNAPSHOT_SCHEMA_VERSION {
            return Err(AppError::InvalidPayload(format!(
                "unsupported snapshot schema version {}",
                self.schema_version
            )));
        }

        let auth_json = self
            .state_db
            .get("antigravityAuthStatus")
            .and_then(|v| v.as_deref())
            .map(|raw| {
                serde_json::from_str::<serde_json::Value>(raw).map_err(|e| {
                    AppError::InvalidPayload(format!("antigravityAuthStatus is not valid JSON: {e}"))
                })
            })
            .transpose()?;

        let state_email = auth_json
            .as_ref()
            .and_then(|j| j.get("email"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let app_storage_email = self
            .app_storage
            .get("agy.onboarding.lastLoginUsername")
            .or_else(|| self.app_storage.get("jetski.onboarding.lastLoginUsername"))
            .and_then(|opt| opt.as_ref())
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let email = state_email
            .or(app_storage_email)
            .ok_or_else(|| AppError::AuthStateMissing("missing account email".into()))?;

        let api_key = auth_json
            .as_ref()
            .and_then(|j| j.get("apiKey"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let oauth_token = self
            .state_db
            .get("antigravityUnifiedStateSync.oauthToken")
            .and_then(|v| v.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let display_name = auth_json
            .as_ref()
            .and_then(|j| j.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let token_hash = if let Some(tok) = oauth_token {
            sha256_hex(tok.as_bytes())
        } else if let Some(cred) = self.credential.as_ref().filter(|c| !c.blob.is_empty()) {
            sha256_hex(&cred.blob)
        } else {
            return Err(AppError::AuthStateMissing(
                "missing antigravityUnifiedStateSync.oauthToken and gemini:antigravity credential"
                    .into(),
            ));
        };
        let _ = api_key;

        let fp_input = format!("{}\0{token_hash}", email.to_lowercase());
        let fingerprint = sha256_hex(fp_input.as_bytes());

        Ok(SnapshotIdentity {
            fingerprint,
            masked_email: mask_email(email),
            display_name,
        })
    }

    /// Captures the live Antigravity auth state without mutating any files (cookies excluded).
    pub fn capture(
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
    ) -> Result<Self, AppError> {
        Self::capture_with_options(paths, creds, false)
    }

    /// Captures the live Antigravity auth state without mutating any files.
    pub fn capture_with_options(
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
        include_cookies: bool,
    ) -> Result<Self, AppError> {
        let db_path = paths.state_db_path();
        if !db_path.exists() {
            return Err(AppError::AntigravityNotFound(db_path.display().to_string()));
        }

        let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
        let mut state_db = BTreeMap::new();
        for key in STATE_DB_KEYS {
            let val: Option<String> = conn
                .query_row(
                    "SELECT value FROM ItemTable WHERE key = ?1",
                    [key],
                    |row| row.get(0),
                )
                .optional()?;
            state_db.insert(key.to_string(), val);
        }

        let mut app_storage = BTreeMap::new();
        let app_storage_path = paths.app_storage_path();
        if app_storage_path.exists() {
            let raw = std::fs::read_to_string(&app_storage_path)?;
            let parsed: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
                AppError::InvalidPayload(format!("failed to parse app_storage.json: {e}"))
            })?;
            let obj = parsed.as_object().ok_or_else(|| {
                AppError::InvalidPayload("app_storage.json root is not an object".into())
            })?;
            for key in APP_STORAGE_KEYS {
                app_storage.insert(key.to_string(), obj.get(key).cloned());
            }
        } else {
            for key in APP_STORAGE_KEYS {
                app_storage.insert(key.to_string(), None);
            }
        }

        let credential = creds.read(CREDENTIAL_TARGET)?;
        let cred_scope_path = paths.cred_scope_path();
        let credential_user_scope = if cred_scope_path.exists() {
            Some(std::fs::read(&cred_scope_path)?)
        } else {
            None
        };

        let cookies_b64 = if include_cookies {
            let cpath = cookies_path(paths);
            if cpath.exists() {
                let bytes = std::fs::read(&cpath)?;
                Some(B64.encode(bytes))
            } else {
                None
            }
        } else {
            None
        };

        let snapshot = Self {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            state_db,
            app_storage,
            credential,
            credential_user_scope,
            cookies_b64,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    /// Probes the live Antigravity installation for a signed-in identity without failing when signed out.
    pub fn probe_live(
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
    ) -> Result<Option<SnapshotIdentity>, AppError> {
        match Self::capture_with_options(paths, creds, false) {
            Ok(snap) => Ok(Some(snap.validate()?)),
            Err(AppError::AuthStateMissing(_)) | Err(AppError::AntigravityNotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Applies this validated snapshot atomically to Antigravity storage and credentials (cookies excluded).
    pub fn apply(
        &self,
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
    ) -> Result<(), AppError> {
        self.apply_with_options(paths, creds, false)
    }

    /// Applies this validated snapshot atomically to Antigravity storage and credentials.
    pub fn apply_with_options(
        &self,
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
        include_cookies: bool,
    ) -> Result<(), AppError> {
        self.validate()?;

        let db_path = paths.state_db_path();
        if !db_path.exists() {
            return Err(AppError::AntigravityNotFound(db_path.display().to_string()));
        }

        let bak_path = db_path.with_file_name("state.vscdb.pre-swap.bak");
        std::fs::copy(&db_path, &bak_path)?;

        let db_result = (|| -> Result<(), AppError> {
            let mut conn = Connection::open(&db_path)?;
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            for key in STATE_DB_KEYS {
                match self.state_db.get(key).and_then(|v| v.as_deref()) {
                    Some(val) => {
                        tx.execute(
                            "INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)",
                            [key, val],
                        )?;
                    }
                    None => {
                        tx.execute("DELETE FROM ItemTable WHERE key = ?1", [key])?;
                    }
                }
            }
            tx.commit()?;
            Ok(())
        })();

        if let Err(err) = db_result {
            let _ = std::fs::copy(&bak_path, &db_path);
            return Err(err);
        }

        // Update app_storage.json (preserve all non-auth keys)
        let app_storage_path = paths.app_storage_path();
        if app_storage_path.exists() {
            let raw = std::fs::read_to_string(&app_storage_path)?;
            let mut root: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&raw)
                .map_err(|e| {
                    AppError::InvalidPayload(format!("failed to parse app_storage.json: {e}"))
                })?;

            for key in APP_STORAGE_KEYS {
                match self.app_storage.get(key).and_then(|v| v.as_ref()) {
                    Some(val) => {
                        root.insert(key.to_string(), val.clone());
                    }
                    None => {
                        root.remove(key);
                    }
                }
            }
            let updated = serde_json::to_vec_pretty(&serde_json::Value::Object(root))
                .map_err(|e| AppError::InvalidPayload(e.to_string()))?;
            atomic_write(&app_storage_path, &updated)?;
        }

        // Update Windows Credential Manager target
        match &self.credential {
            Some(cred) => creds.write(CREDENTIAL_TARGET, cred)?,
            None => creds.delete(CREDENTIAL_TARGET)?,
        }

        // Update credential-user-scope
        let cred_scope_path = paths.cred_scope_path();
        match &self.credential_user_scope {
            Some(bytes) => atomic_write(&cred_scope_path, bytes)?,
            None if cred_scope_path.exists() => std::fs::remove_file(&cred_scope_path)?,
            None => {}
        }

        // Update Network/Cookies if requested and present in snapshot
        if include_cookies {
            if let Some(b64) = &self.cookies_b64 {
                let bytes = B64.decode(b64).map_err(|e| {
                    AppError::InvalidPayload(format!("invalid cookies_b64 payload: {e}"))
                })?;
                atomic_write(&cookies_path(paths), &bytes)?;
            }
        }

        let _ = std::fs::remove_file(&bak_path);
        Ok(())
    }

    /// Clears only the active Antigravity auth keys, credential, and optionally Network/Cookies.
    pub fn clear_active_auth(
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
        clear_cookies: bool,
    ) -> Result<(), AppError> {
        let db_path = paths.state_db_path();
        if db_path.exists() {
            let mut conn = Connection::open(&db_path)?;
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            for key in STATE_DB_KEYS {
                tx.execute("DELETE FROM ItemTable WHERE key = ?1", [key])?;
            }
            tx.commit()?;
        }

        let app_storage_path = paths.app_storage_path();
        if app_storage_path.exists() {
            let raw = std::fs::read_to_string(&app_storage_path)?;
            let mut root: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&raw)
                .map_err(|e| {
                    AppError::InvalidPayload(format!("failed to parse app_storage.json: {e}"))
                })?;
            for key in APP_STORAGE_KEYS {
                root.remove(key);
            }
            let updated = serde_json::to_vec_pretty(&serde_json::Value::Object(root))
                .map_err(|e| AppError::InvalidPayload(e.to_string()))?;
            atomic_write(&app_storage_path, &updated)?;
        }

        creds.delete(CREDENTIAL_TARGET)?;

        let cred_scope_path = paths.cred_scope_path();
        if cred_scope_path.exists() {
            std::fs::remove_file(&cred_scope_path)?;
        }

        if clear_cookies {
            let cpath = cookies_path(paths);
            if cpath.exists() {
                std::fs::remove_file(&cpath)?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
pub mod test_helpers {
    use super::*;
    use std::path::Path;

    pub fn seed_antigravity_dir(
        root: &Path,
        email: &str,
        oauth_token: &str,
        creds: &dyn CredentialStore,
    ) -> AntigravityPaths {
        let exe_path = root.join("bin").join("Antigravity.exe");
        let appdata_dir = root.join("appdata");
        std::fs::create_dir_all(exe_path.parent().unwrap()).unwrap();
        std::fs::write(&exe_path, b"").unwrap();

        let paths = AntigravityPaths {
            exe_path,
            appdata_dir,
        };
        let db_path = paths.state_db_path();
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();

        let conn = Connection::open(&db_path).unwrap();
        conn.execute(
            "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)",
            [],
        )
        .unwrap();

        let auth_json = serde_json::json!({
            "name": "Test User",
            "apiKey": format!("key-for-{email}"),
            "email": email,
            "userStatusProtoBinaryBase64": "Cg=="
        })
        .to_string();

        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            ["antigravityAuthStatus", auth_json.as_str()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            ["antigravityUnifiedStateSync.oauthToken", oauth_token],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            ["antigravityUnifiedStateSync.userStatus", "dXNlcgo="],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            ["antigravityUnifiedStateSync.modelCredits", "Y3JlZGl0cw=="],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            ["antigravity.profileUrl", "https://example.com/avatar.png"],
        )
        .unwrap();
        // Preserved non-auth keys
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            ["google.antigravity", "{\"codeium.installationId\":\"keep-me\"}"],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            ["antigravityUnifiedStateSync.theme", "dark-theme-blob"],
        )
        .unwrap();

        let app_storage = serde_json::json!({
            "projectsOrder": ["proj-a", "proj-b"],
            "jetski.onboarding.lastLoginUsername": email,
            "jetski.onboarding.lastLoginIsGcpTos": "true"
        });
        std::fs::write(
            paths.app_storage_path(),
            serde_json::to_vec_pretty(&app_storage).unwrap(),
        )
        .unwrap();
        std::fs::write(paths.cred_scope_path(), b"scope-bytes-v1").unwrap();

        creds
            .write(
                CREDENTIAL_TARGET,
                &GenericCredential {
                    user_name: Some(email.to_string()),
                    blob: oauth_token.as_bytes().to_vec(),
                },
            )
            .unwrap();

        paths
    }
}

#[cfg(test)]
mod tests {
    use super::test_helpers::seed_antigravity_dir;
    use super::*;
    use crate::core::credentials::test_store::MemoryCredentialStore;
    use tempfile::tempdir;

    #[test]
    fn mask_email_formats_cleanly() {
        assert_eq!(mask_email("alice@example.com"), "a***@example.com");
        assert_eq!(mask_email("invalid"), "***");
    }

    #[test]
    fn capture_and_apply_preserves_non_auth_keys() {
        let dir = tempdir().unwrap();
        let creds = MemoryCredentialStore::default();
        let paths = seed_antigravity_dir(dir.path(), "one@example.com", "tok-1", &creds);

        let snap_one = AuthSnapshot::capture(&paths, &creds).unwrap();
        let id_one = snap_one.validate().unwrap();
        assert_eq!(id_one.masked_email, "o***@example.com");

        // Switch live directory to account two
        let _ = seed_antigravity_dir(dir.path(), "two@example.com", "tok-2", &creds);

        // Apply account one back
        snap_one.apply(&paths, &creds).unwrap();

        // Verify auth reverted to one@example.com
        let live_after = AuthSnapshot::capture(&paths, &creds).unwrap();
        assert_eq!(live_after.validate().unwrap().fingerprint, id_one.fingerprint);
        assert_eq!(
            creds.read(CREDENTIAL_TARGET).unwrap().unwrap().user_name.as_deref(),
            Some("one@example.com")
        );

        // Verify preserved keys remain untouched
        let conn = Connection::open(paths.state_db_path()).unwrap();
        let theme: String = conn
            .query_row(
                "SELECT value FROM ItemTable WHERE key = 'antigravityUnifiedStateSync.theme'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(theme, "dark-theme-blob");

        let app_storage: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(paths.app_storage_path()).unwrap())
                .unwrap();
        assert_eq!(app_storage["projectsOrder"], serde_json::json!(["proj-a", "proj-b"]));
        assert_eq!(app_storage["jetski.onboarding.lastLoginUsername"], "one@example.com");
    }

    #[test]
    fn validate_rejects_missing_oauth_token() {
        let mut snap = AuthSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            state_db: BTreeMap::new(),
            app_storage: BTreeMap::new(),
            credential: None,
            credential_user_scope: None,
            cookies_b64: None,
        };
        snap.state_db.insert(
            "antigravityAuthStatus".into(),
            Some(r#"{"email":"a@b.com","apiKey":"k"}"#.into()),
        );
        let err = snap.validate().unwrap_err();
        assert!(matches!(err, AppError::AuthStateMissing(_)));
    }

    #[test]
    fn validate_accepts_hub_credential_with_app_storage_email() {
        let mut snap = AuthSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            state_db: BTreeMap::new(),
            app_storage: BTreeMap::new(),
            credential: Some(GenericCredential {
                user_name: Some("antigravity".into()),
                blob: b"hub-oauth-blob".to_vec(),
            }),
            credential_user_scope: None,
            cookies_b64: None,
        };
        snap.app_storage.insert(
            "agy.onboarding.lastLoginUsername".into(),
            Some(serde_json::json!("hubuser@example.com")),
        );
        let id = snap.validate().unwrap();
        assert_eq!(id.masked_email, "h***@example.com");
    }

    #[test]
    fn cookies_capture_and_apply_round_trip() {
        let dir = tempdir().unwrap();
        let creds = MemoryCredentialStore::default();
        let paths = seed_antigravity_dir(dir.path(), "cook@example.com", "tok-c", &creds);

        let cpath = cookies_path(&paths);
        std::fs::create_dir_all(cpath.parent().unwrap()).unwrap();
        std::fs::write(&cpath, b"sqlite-cookie-bytes").unwrap();

        let without_cookies = AuthSnapshot::capture_with_options(&paths, &creds, false).unwrap();
        assert!(without_cookies.cookies_b64.is_none());

        let with_cookies = AuthSnapshot::capture_with_options(&paths, &creds, true).unwrap();
        assert!(with_cookies.cookies_b64.is_some());

        std::fs::write(&cpath, b"different-cookies").unwrap();
        with_cookies.apply_with_options(&paths, &creds, true).unwrap();
        assert_eq!(std::fs::read(&cpath).unwrap(), b"sqlite-cookie-bytes");
    }

    #[test]
    fn clear_active_auth_and_probe_live_preserve_non_auth_keys() {
        let dir = tempdir().unwrap();
        let creds = MemoryCredentialStore::default();
        let paths = seed_antigravity_dir(dir.path(), "live@example.com", "tok-l", &creds);
        let cpath = cookies_path(&paths);
        std::fs::create_dir_all(cpath.parent().unwrap()).unwrap();
        std::fs::write(&cpath, b"cookie-data").unwrap();

        let probed = AuthSnapshot::probe_live(&paths, &creds).unwrap();
        assert_eq!(
            probed.as_ref().map(|p| p.masked_email.as_str()),
            Some("l***@example.com")
        );

        AuthSnapshot::clear_active_auth(&paths, &creds, false).unwrap();
        assert!(AuthSnapshot::probe_live(&paths, &creds).unwrap().is_none());
        assert!(creds.read(CREDENTIAL_TARGET).unwrap().is_none());
        assert!(cpath.exists(), "cookies should be kept when clear_cookies=false");

        // Non-auth keys must remain intact
        let conn = Connection::open(paths.state_db_path()).unwrap();
        let theme: String = conn
            .query_row(
                "SELECT value FROM ItemTable WHERE key = 'antigravityUnifiedStateSync.theme'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(theme, "dark-theme-blob");

        let app_storage: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(paths.app_storage_path()).unwrap())
                .unwrap();
        assert_eq!(app_storage["projectsOrder"], serde_json::json!(["proj-a", "proj-b"]));
        assert!(app_storage.get("jetski.onboarding.lastLoginUsername").is_none());

        AuthSnapshot::clear_active_auth(&paths, &creds, true).unwrap();
        assert!(!cpath.exists(), "cookies should be deleted when clear_cookies=true");
    }
}
