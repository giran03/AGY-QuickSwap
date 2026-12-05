use crate::core::credentials::CredentialStore;
use crate::core::discovery::AntigravityPaths;
use crate::core::dpapi;
use crate::core::snapshot::AuthSnapshot;
use crate::core::vault_crypto;
use crate::error::{atomic_write, AppError};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const PROFILES_FILE: &str = "profiles.json";
const ROLLBACK_FILE: &str = "_last_rollback.dpapi";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProfileMeta {
    pub id: String,
    pub label: String,
    pub color: String,
    pub masked_email: String,
    pub fingerprint: String,
    pub created_at: u64,
    pub last_used_at: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub sort_order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ImportSummary {
    pub imported: usize,
    pub updated: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExportedProfile {
    meta: ProfileMeta,
    snapshot: AuthSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VaultExportPayload {
    profiles: Vec<ExportedProfile>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ProfileIndex {
    profiles: Vec<ProfileMeta>,
}

fn sort_profiles(profiles: &mut [ProfileMeta]) {
    profiles.sort_by_key(|p| (!p.pinned, p.sort_order, p.created_at));
}

pub struct Vault {
    dir: PathBuf,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Vault {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join(PROFILES_FILE)
    }

    fn blob_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.dpapi"))
    }

    fn rollback_path(&self) -> PathBuf {
        self.dir.join(ROLLBACK_FILE)
    }

    fn load_index(&self) -> Result<ProfileIndex, AppError> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(ProfileIndex::default());
        }
        let raw = std::fs::read_to_string(&path)?;
        serde_json::from_str::<ProfileIndex>(&raw)
            .map_err(|e| AppError::InvalidPayload(format!("corrupt profiles.json: {e}")))
    }

    fn save_index(&self, index: &ProfileIndex) -> Result<(), AppError> {
        let json = serde_json::to_vec_pretty(index)
            .map_err(|e| AppError::InvalidPayload(e.to_string()))?;
        atomic_write(&self.index_path(), &json)
    }

    fn write_encrypted_snapshot(
        &self,
        path: &std::path::Path,
        snap: &AuthSnapshot,
    ) -> Result<(), AppError> {
        let json =
            serde_json::to_vec(snap).map_err(|e| AppError::InvalidPayload(e.to_string()))?;
        let encrypted = dpapi::protect(&json)?;
        atomic_write(path, &encrypted)
    }

    fn read_encrypted_snapshot(&self, path: &std::path::Path) -> Result<AuthSnapshot, AppError> {
        let encrypted = std::fs::read(path)?;
        let plaintext = dpapi::unprotect(&encrypted)?;
        let snap: AuthSnapshot = serde_json::from_slice(&plaintext).map_err(|e| {
            AppError::InvalidPayload(format!("corrupt encrypted snapshot payload: {e}"))
        })?;
        snap.validate()?;
        Ok(snap)
    }

    pub fn list_profiles(&self) -> Result<Vec<ProfileMeta>, AppError> {
        let mut profiles = self.load_index()?.profiles;
        sort_profiles(&mut profiles);
        Ok(profiles)
    }

    pub fn has_rollback(&self) -> bool {
        self.rollback_path().exists()
    }

    /// Captures the currently signed-in Antigravity account into the DPAPI vault (cookies excluded).
    pub fn capture_current(
        &self,
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
        label: String,
        color: String,
    ) -> Result<ProfileMeta, AppError> {
        self.capture_current_with_options(paths, creds, label, color, false)
    }

    /// Captures the currently signed-in Antigravity account into the DPAPI vault.
    pub fn capture_current_with_options(
        &self,
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
        label: String,
        color: String,
        include_cookies: bool,
    ) -> Result<ProfileMeta, AppError> {
        let trimmed_label = label.trim().to_string();
        if trimmed_label.is_empty() {
            return Err(AppError::InvalidPayload("profile label cannot be empty".into()));
        }
        let trimmed_color = if color.trim().is_empty() {
            "#4f8cff".to_string()
        } else {
            color.trim().to_string()
        };

        let snap = AuthSnapshot::capture_with_options(paths, creds, include_cookies)?;
        let identity = snap.validate()?;
        let now = now_unix_secs();

        let mut index = self.load_index()?;
        if let Some(existing) = index
            .profiles
            .iter_mut()
            .find(|p| p.fingerprint == identity.fingerprint)
        {
            existing.label = trimmed_label;
            existing.color = trimmed_color;
            existing.masked_email = identity.masked_email;
            existing.last_used_at = now;
            let updated = existing.clone();
            self.write_encrypted_snapshot(&self.blob_path(&updated.id), &snap)?;
            self.save_index(&index)?;
            return Ok(updated);
        }

        let next_sort_order = index
            .profiles
            .iter()
            .map(|p| p.sort_order)
            .max()
            .unwrap_or(-1)
            + 1;

        let meta = ProfileMeta {
            id: Uuid::new_v4().to_string(),
            label: trimmed_label,
            color: trimmed_color,
            masked_email: identity.masked_email,
            fingerprint: identity.fingerprint,
            created_at: now,
            last_used_at: now,
            pinned: false,
            sort_order: next_sort_order,
        };
        self.write_encrypted_snapshot(&self.blob_path(&meta.id), &snap)?;
        index.profiles.push(meta.clone());
        sort_profiles(&mut index.profiles);
        self.save_index(&index)?;
        Ok(meta)
    }

    pub fn pin_profile(&self, id: &str, pinned: bool) -> Result<ProfileMeta, AppError> {
        let mut index = self.load_index()?;
        let profile = index
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::ProfileNotFound(id.to_string()))?;
        profile.pinned = pinned;
        let updated = profile.clone();
        sort_profiles(&mut index.profiles);
        self.save_index(&index)?;
        Ok(updated)
    }

    pub fn reorder_profiles(&self, ordered_ids: &[String]) -> Result<Vec<ProfileMeta>, AppError> {
        let mut index = self.load_index()?;
        let order_map: HashMap<&str, i32> = ordered_ids
            .iter()
            .enumerate()
            .map(|(idx, id)| (id.as_str(), idx as i32))
            .collect();

        let mut next_tail = ordered_ids.len() as i32;
        for profile in &mut index.profiles {
            if let Some(&pos) = order_map.get(profile.id.as_str()) {
                profile.sort_order = pos;
            } else {
                profile.sort_order = next_tail;
                next_tail += 1;
            }
        }
        sort_profiles(&mut index.profiles);
        self.save_index(&index)?;
        Ok(index.profiles)
    }

    pub fn rename_profile(
        &self,
        id: &str,
        new_label: String,
        new_color: Option<String>,
    ) -> Result<ProfileMeta, AppError> {
        let trimmed = new_label.trim().to_string();
        if trimmed.is_empty() {
            return Err(AppError::InvalidPayload("profile label cannot be empty".into()));
        }

        let mut index = self.load_index()?;
        let profile = index
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::ProfileNotFound(id.to_string()))?;

        profile.label = trimmed;
        if let Some(c) = new_color.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            profile.color = c;
        }
        let updated = profile.clone();
        self.save_index(&index)?;
        Ok(updated)
    }

    pub fn delete_profile(&self, id: &str) -> Result<(), AppError> {
        let mut index = self.load_index()?;
        let before = index.profiles.len();
        index.profiles.retain(|p| p.id != id);
        if index.profiles.len() == before {
            return Err(AppError::ProfileNotFound(id.to_string()));
        }
        let blob = self.blob_path(id);
        if blob.exists() {
            std::fs::remove_file(blob)?;
        }
        self.save_index(&index)?;
        Ok(())
    }

    /// Returns the vault profile ID matching the currently active Antigravity account, if any.
    pub fn detect_active_profile(
        &self,
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
    ) -> Result<Option<String>, AppError> {
        let snap = match AuthSnapshot::capture(paths, creds) {
            Ok(s) => s,
            Err(AppError::AuthStateMissing(_)) | Err(AppError::AntigravityNotFound(_)) => {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let identity = snap.validate()?;
        let index = self.load_index()?;
        Ok(index
            .profiles
            .into_iter()
            .find(|p| p.fingerprint == identity.fingerprint)
            .map(|p| p.id))
    }

    /// Pre-flight validates target, refreshes active profile if known, snapshots live state to `_last_rollback`, and swaps atomically (cookies excluded).
    pub fn swap_to_profile(
        &self,
        id: &str,
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
    ) -> Result<ProfileMeta, AppError> {
        self.swap_to_profile_with_options(id, paths, creds, false)
    }

    /// Pre-flight validates target, refreshes active profile if known, snapshots live state to `_last_rollback`, and swaps atomically.
    pub fn swap_to_profile_with_options(
        &self,
        id: &str,
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
        include_cookies: bool,
    ) -> Result<ProfileMeta, AppError> {
        let mut index = self.load_index()?;
        if !index.profiles.iter().any(|p| p.id == id) {
            return Err(AppError::ProfileNotFound(id.to_string()));
        }

        let blob = self.blob_path(id);
        if !blob.exists() {
            return Err(AppError::ProfileNotFound(id.to_string()));
        }

        // Pre-flight: decrypt & validate target before touching live files
        let target_snap = self.read_encrypted_snapshot(&blob)?;

        // Auto-refresh currently active vault profile before swapping away
        if let Ok(Some(active_id)) = self.detect_active_profile(paths, creds) {
            if active_id != id {
                if let Ok(live_snap) =
                    AuthSnapshot::capture_with_options(paths, creds, include_cookies)
                {
                    if let Ok(live_identity) = live_snap.validate() {
                        if self
                            .write_encrypted_snapshot(&self.blob_path(&active_id), &live_snap)
                            .is_ok()
                        {
                            if let Some(active_meta) =
                                index.profiles.iter_mut().find(|p| p.id == active_id)
                            {
                                active_meta.masked_email = live_identity.masked_email;
                                active_meta.fingerprint = live_identity.fingerprint;
                                active_meta.last_used_at = now_unix_secs();
                            }
                        }
                    }
                }
            }
        }

        // Save current live state to _last_rollback.dpapi if valid
        let rollback_saved =
            if let Ok(live) = AuthSnapshot::capture_with_options(paths, creds, include_cookies) {
                self.write_encrypted_snapshot(&self.rollback_path(), &live)
                    .is_ok()
            } else {
                false
            };

        if let Err(err) = target_snap.apply_with_options(paths, creds, include_cookies) {
            if rollback_saved {
                if let Ok(rb) = self.read_encrypted_snapshot(&self.rollback_path()) {
                    let _ = rb.apply_with_options(paths, creds, include_cookies);
                }
            }
            return Err(err);
        }

        let now = now_unix_secs();
        let profile = index
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::ProfileNotFound(id.to_string()))?;
        profile.last_used_at = now;
        let updated = profile.clone();
        self.save_index(&index)?;
        Ok(updated)
    }

    /// Exports all vault profiles into a password-protected `.agyswap` file.
    pub fn export_encrypted(&self, password: &str, dest_path: &Path) -> Result<usize, AppError> {
        let mut profiles = self.load_index()?.profiles;
        sort_profiles(&mut profiles);

        let mut exported = Vec::with_capacity(profiles.len());
        for meta in profiles {
            let blob = self.blob_path(&meta.id);
            if !blob.exists() {
                return Err(AppError::ProfileNotFound(meta.id));
            }
            let snapshot = self.read_encrypted_snapshot(&blob)?;
            exported.push(ExportedProfile { meta, snapshot });
        }

        let count = exported.len();
        let payload = VaultExportPayload { profiles: exported };
        let plaintext =
            serde_json::to_vec(&payload).map_err(|e| AppError::InvalidPayload(e.to_string()))?;
        let encrypted = vault_crypto::encrypt_payload(password, &plaintext)?;
        atomic_write(dest_path, &encrypted)?;
        Ok(count)
    }

    /// Imports profiles from a password-protected `.agyswap` file, re-encrypting with local DPAPI.
    pub fn import_encrypted(
        &self,
        password: &str,
        src_path: &Path,
    ) -> Result<ImportSummary, AppError> {
        let raw = std::fs::read(src_path)?;
        let plaintext = vault_crypto::decrypt_payload(password, &raw)?;
        let payload: VaultExportPayload = serde_json::from_slice(&plaintext).map_err(|e| {
            AppError::InvalidPayload(format!("corrupt decrypted .agyswap payload: {e}"))
        })?;

        let mut index = self.load_index()?;
        let mut summary = ImportSummary::default();

        for item in payload.profiles {
            let identity = item.snapshot.validate()?;
            if let Some(existing) = index
                .profiles
                .iter_mut()
                .find(|p| p.id == item.meta.id || p.fingerprint == identity.fingerprint)
            {
                if existing.fingerprint == identity.fingerprint
                    && item.meta.last_used_at <= existing.last_used_at
                {
                    summary.skipped += 1;
                    continue;
                }
                existing.label = item.meta.label;
                existing.color = item.meta.color;
                existing.masked_email = identity.masked_email;
                existing.fingerprint = identity.fingerprint;
                existing.last_used_at = item.meta.last_used_at.max(existing.last_used_at);
                existing.pinned = item.meta.pinned;
                let existing_id = existing.id.clone();
                self.write_encrypted_snapshot(&self.blob_path(&existing_id), &item.snapshot)?;
                summary.updated += 1;
            } else {
                let mut meta = item.meta;
                meta.masked_email = identity.masked_email;
                meta.fingerprint = identity.fingerprint;
                self.write_encrypted_snapshot(&self.blob_path(&meta.id), &item.snapshot)?;
                index.profiles.push(meta);
                summary.imported += 1;
            }
        }

        sort_profiles(&mut index.profiles);
        self.save_index(&index)?;
        Ok(summary)
    }

    /// Restores the pre-swap `_last_rollback.dpapi` snapshot.
    pub fn rollback_last_swap(
        &self,
        paths: &AntigravityPaths,
        creds: &dyn CredentialStore,
    ) -> Result<(), AppError> {
        let rb_path = self.rollback_path();
        if !rb_path.exists() {
            return Err(AppError::RollbackUnavailable);
        }
        let rb_snap = self.read_encrypted_snapshot(&rb_path)?;
        rb_snap.apply(paths, creds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::credentials::test_store::MemoryCredentialStore;
    use crate::core::snapshot::test_helpers::seed_antigravity_dir;
    use tempfile::tempdir;

    #[test]
    fn vault_crud_and_active_detection() {
        let dir = tempdir().unwrap();
        let ag_dir = dir.path().join("ag");
        let vault = Vault::new(dir.path().join("vault"));
        let creds = MemoryCredentialStore::default();

        let paths = seed_antigravity_dir(&ag_dir, "work@example.com", "tok-work", &creds);
        let p1 = vault
            .capture_current(&paths, &creds, "Work".into(), "#4f8cff".into())
            .unwrap();

        assert_eq!(vault.list_profiles().unwrap().len(), 1);
        assert_eq!(
            vault.detect_active_profile(&paths, &creds).unwrap().as_deref(),
            Some(p1.id.as_str())
        );

        let renamed = vault
            .rename_profile(&p1.id, "Work Primary".into(), Some("#34c759".into()))
            .unwrap();
        assert_eq!(renamed.label, "Work Primary");
        assert_eq!(renamed.color, "#34c759");

        vault.delete_profile(&p1.id).unwrap();
        assert!(vault.list_profiles().unwrap().is_empty());
        assert_eq!(vault.detect_active_profile(&paths, &creds).unwrap(), None);
    }

    #[test]
    fn swap_rejects_corrupt_blob_before_touching_live_state() {
        let dir = tempdir().unwrap();
        let ag_dir = dir.path().join("ag");
        let vault = Vault::new(dir.path().join("vault"));
        let creds = MemoryCredentialStore::default();

        let paths = seed_antigravity_dir(&ag_dir, "one@example.com", "tok-1", &creds);
        let p1 = vault
            .capture_current(&paths, &creds, "One".into(), "#4f8cff".into())
            .unwrap();

        // Corrupt p1's encrypted blob
        std::fs::write(vault.blob_path(&p1.id), b"corrupted-bytes").unwrap();

        // Switch live state to two@example.com
        let _ = seed_antigravity_dir(&ag_dir, "two@example.com", "tok-2", &creds);
        let two_before = AuthSnapshot::capture(&paths, &creds).unwrap().validate().unwrap();

        let err = vault.swap_to_profile(&p1.id, &paths, &creds).unwrap_err();
        assert!(matches!(err, AppError::Crypto(_)));

        // Live state must remain untouched
        let two_after = AuthSnapshot::capture(&paths, &creds).unwrap().validate().unwrap();
        assert_eq!(two_before.fingerprint, two_after.fingerprint);
        assert!(!vault.has_rollback());
    }

    #[test]
    fn swap_and_manual_rollback_round_trip() {
        let dir = tempdir().unwrap();
        let ag_dir = dir.path().join("ag");
        let vault = Vault::new(dir.path().join("vault"));
        let creds = MemoryCredentialStore::default();

        let paths = seed_antigravity_dir(&ag_dir, "one@example.com", "tok-1", &creds);
        let p1 = vault
            .capture_current(&paths, &creds, "One".into(), "#4f8cff".into())
            .unwrap();

        let _ = seed_antigravity_dir(&ag_dir, "two@example.com", "tok-2", &creds);
        let two_fp = AuthSnapshot::capture(&paths, &creds)
            .unwrap()
            .validate()
            .unwrap()
            .fingerprint;

        vault.swap_to_profile(&p1.id, &paths, &creds).unwrap();
        assert!(vault.has_rollback());
        assert_eq!(
            vault.detect_active_profile(&paths, &creds).unwrap().as_deref(),
            Some(p1.id.as_str())
        );

        // Manual rollback restores two@example.com
        vault.rollback_last_swap(&paths, &creds).unwrap();
        let restored_fp = AuthSnapshot::capture(&paths, &creds)
            .unwrap()
            .validate()
            .unwrap()
            .fingerprint;
        assert_eq!(restored_fp, two_fp);
    }

    #[test]
    fn auto_refresh_updates_active_snapshot_before_swap() {
        let dir = tempdir().unwrap();
        let ag_dir = dir.path().join("ag");
        let vault = Vault::new(dir.path().join("vault"));
        let creds = MemoryCredentialStore::default();

        let paths = seed_antigravity_dir(&ag_dir, "one@example.com", "tok-1", &creds);
        let p1 = vault
            .capture_current_with_options(&paths, &creds, "One".into(), "#4f8cff".into(), true)
            .unwrap();

        let _ = seed_antigravity_dir(&ag_dir, "two@example.com", "tok-2", &creds);
        let p2 = vault
            .capture_current_with_options(&paths, &creds, "Two".into(), "#34c759".into(), true)
            .unwrap();

        // While p2 is active, simulate live cookies changing in Antigravity
        let cookies = paths.appdata_dir.join("Network").join("Cookies");
        std::fs::create_dir_all(cookies.parent().unwrap()).unwrap();
        std::fs::write(&cookies, b"updated-live-cookies").unwrap();

        // Swap from p2 -> p1; should auto-refresh p2's stored snapshot first
        vault
            .swap_to_profile_with_options(&p1.id, &paths, &creds, true)
            .unwrap();

        let refreshed_p2 = vault.read_encrypted_snapshot(&vault.blob_path(&p2.id)).unwrap();
        assert!(refreshed_p2.cookies_b64.is_some());

        // Swap back to p2 and verify the updated cookies were preserved
        std::fs::write(&cookies, b"other-cookies").unwrap();
        vault
            .swap_to_profile_with_options(&p2.id, &paths, &creds, true)
            .unwrap();
        assert_eq!(std::fs::read(&cookies).unwrap(), b"updated-live-cookies");
    }

    #[test]
    fn pin_and_reorder_profiles_sort_pinned_first() {
        let dir = tempdir().unwrap();
        let ag_dir = dir.path().join("ag");
        let vault = Vault::new(dir.path().join("vault"));
        let creds = MemoryCredentialStore::default();

        let paths = seed_antigravity_dir(&ag_dir, "a@example.com", "tok-a", &creds);
        let pa = vault
            .capture_current(&paths, &creds, "A".into(), "#111111".into())
            .unwrap();

        let _ = seed_antigravity_dir(&ag_dir, "b@example.com", "tok-b", &creds);
        let pb = vault
            .capture_current(&paths, &creds, "B".into(), "#222222".into())
            .unwrap();

        let _ = seed_antigravity_dir(&ag_dir, "c@example.com", "tok-c", &creds);
        let pc = vault
            .capture_current(&paths, &creds, "C".into(), "#333333".into())
            .unwrap();

        vault.pin_profile(&pc.id, true).unwrap();
        let reordered = vault
            .reorder_profiles(&[pb.id.clone(), pa.id.clone(), pc.id.clone()])
            .unwrap();
        let ids: Vec<&str> = reordered.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec![pc.id.as_str(), pb.id.as_str(), pa.id.as_str()]);
    }

    #[test]
    fn encrypted_export_and_import_round_trip_and_wrong_password() {
        let dir = tempdir().unwrap();
        let ag_dir = dir.path().join("ag");
        let src_vault = Vault::new(dir.path().join("src_vault"));
        let dst_vault = Vault::new(dir.path().join("dst_vault"));
        let creds = MemoryCredentialStore::default();

        let paths = seed_antigravity_dir(&ag_dir, "one@example.com", "tok-1", &creds);
        let p1 = src_vault
            .capture_current(&paths, &creds, "One".into(), "#4f8cff".into())
            .unwrap();

        let _ = seed_antigravity_dir(&ag_dir, "two@example.com", "tok-2", &creds);
        let _p2 = src_vault
            .capture_current(&paths, &creds, "Two".into(), "#34c759".into())
            .unwrap();

        let export_file = dir.path().join("backup.agyswap");
        let count = src_vault
            .export_encrypted("correct-horse-battery", &export_file)
            .unwrap();
        assert_eq!(count, 2);

        // Wrong password must fail
        let wrong_err = dst_vault
            .import_encrypted("wrong-password", &export_file)
            .unwrap_err();
        assert!(matches!(wrong_err, AppError::Crypto(_)));

        // Correct password imports both profiles
        let summary = dst_vault
            .import_encrypted("correct-horse-battery", &export_file)
            .unwrap();
        assert_eq!(
            summary,
            ImportSummary {
                imported: 2,
                updated: 0,
                skipped: 0,
            }
        );
        assert_eq!(dst_vault.list_profiles().unwrap().len(), 2);

        // Importing again skips duplicates cleanly
        let second = dst_vault
            .import_encrypted("correct-horse-battery", &export_file)
            .unwrap();
        assert_eq!(
            second,
            ImportSummary {
                imported: 0,
                updated: 0,
                skipped: 2,
            }
        );

        // Imported snapshot is usable for swapping
        dst_vault.swap_to_profile(&p1.id, &paths, &creds).unwrap();
        assert_eq!(
            dst_vault.detect_active_profile(&paths, &creds).unwrap().as_deref(),
            Some(p1.id.as_str())
        );
    }
}
