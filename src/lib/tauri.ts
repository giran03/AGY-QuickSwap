import { invoke } from "@tauri-apps/api/core";

export type ThemeMode = "light" | "dark" | "system";
export type TrayLeftClick = "menu" | "manager";
export type UpdateMode = "off" | "notify_me" | "automatic";
export type UpdateStatusKind =
  | "idle"
  | "checking"
  | "up_to_date"
  | "available"
  | "downloading"
  | "ready"
  | "installing"
  | "installed"
  | "install_failed";

export interface Settings {
  theme: ThemeMode;
  auto_relaunch: boolean;
  close_to_tray: boolean;
  antigravity_exe_override: string | null;
  antigravity_appdata_override: string | null;
  graceful_close_timeout_ms: number;
  start_with_windows: boolean;
  tray_left_click: TrayLeftClick;
  hotkey_enabled: boolean;
  global_hotkey: string;
  confirm_before_close: boolean;
  auto_force_close: boolean;
  include_cookies: boolean;
  update_mode: UpdateMode;
  last_update_check_at: number | null;
  last_seen_version: string | null;
}

export interface UpdateState {
  configured: boolean;
  current_version: string;
  status: UpdateStatusKind;
  mode: UpdateMode;
  available_version: string | null;
  release_notes: string | null;
  progress_percent: number | null;
  last_checked_at: number | null;
  error: string | null;
  whats_new_version: string | null;
  is_preview?: boolean;
}

export interface RuntimeSnapshot {
  version: string;
  build_profile: "debug" | "release";
  pid: number;
  trace_enabled: boolean;
  profile_count: number;
  antigravity_running: boolean;
  theme: ThemeMode;
  update_mode: UpdateMode;
  tray_left_click: TrayLeftClick;
  hotkey_enabled: boolean;
  start_with_windows: boolean;
  confirm_before_close: boolean;
  auto_force_close: boolean;
  include_cookies: boolean;
}

export interface ProfileMeta {
  id: string;
  label: string;
  color: string;
  masked_email: string;
  fingerprint: string;
  created_at: number;
  last_used_at: number;
  pinned: boolean;
  sort_order: number;
}

export interface LiveAccountStatus {
  signed_in: boolean;
  masked_email: string | null;
  token_hash: string | null;
  active_profile_id: string | null;
}

export interface ImportSummary {
  imported: number;
  updated: number;
  skipped: number;
}

export interface TraySwapConfirmPayload {
  target_id: string;
  target_label: string;
  unsaved_email: string | null;
  antigravity_running: boolean;
}

export interface AntigravityProcessStatus {
  running: boolean;
  main_pids: number[];
  language_server_pids: number[];
}

export interface SwapNeedsForcePayload {
  id: string;
  pids: number[];
}

export interface AppErrorPayload {
  code: string;
  message: string | { pids?: number[] };
}

export interface ParsedError {
  code?: string;
  pids?: number[];
  message: string;
}

export function formatError(err: unknown): ParsedError {
  if (typeof err === "string") {
    try {
      return formatError(JSON.parse(err));
    } catch {
      return { message: err };
    }
  }
  if (err && typeof err === "object") {
    const obj = err as Partial<AppErrorPayload>;
    if (typeof obj.code === "string") {
      if (obj.code === "ProcessStillRunning" && obj.message && typeof obj.message === "object") {
        const pids = Array.isArray(obj.message.pids) ? obj.message.pids : [];
        return {
          code: obj.code,
          pids,
          message: `Antigravity did not close in time (PIDs: ${pids.join(", ") || "unknown"}).`,
        };
      }
      if (obj.code === "RollbackUnavailable") {
        return { code: obj.code, message: "No rollback snapshot is available." };
      }
      return {
        code: obj.code,
        message: typeof obj.message === "string" ? obj.message : obj.code,
      };
    }
    if ("message" in err && typeof (err as { message: unknown }).message === "string") {
      return { message: (err as { message: string }).message };
    }
  }
  return { message: "An unexpected error occurred." };
}

export function getAppVersion(): Promise<string> {
  return invoke<string>("get_app_version");
}

export function getSettings(): Promise<Settings> {
  return invoke<Settings>("get_settings");
}

export function saveSettings(newSettings: Settings): Promise<Settings> {
  return invoke<Settings>("save_settings", { newSettings });
}

export function listProfiles(): Promise<ProfileMeta[]> {
  return invoke<ProfileMeta[]>("list_profiles");
}

export function getActiveProfileId(): Promise<string | null> {
  return invoke<string | null>("get_active_profile_id");
}

export function getAntigravityStatus(): Promise<AntigravityProcessStatus> {
  return invoke<AntigravityProcessStatus>("get_antigravity_status");
}

export function captureCurrentAccount(label: string, color: string): Promise<ProfileMeta> {
  return invoke<ProfileMeta>("capture_current_account", { label, color });
}

export function renameProfile(
  id: string,
  label: string,
  color: string | null
): Promise<ProfileMeta> {
  return invoke<ProfileMeta>("rename_profile", { id, label, color });
}

export function deleteProfile(id: string): Promise<void> {
  return invoke<void>("delete_profile", { id });
}

export function swapAccount(id: string, forceClose: boolean): Promise<ProfileMeta> {
  return invoke<ProfileMeta>("swap_account", { id, forceClose });
}

export function rollbackLastSwap(forceClose: boolean): Promise<void> {
  return invoke<void>("rollback_last_swap", { forceClose });
}

export function hasRollback(): Promise<boolean> {
  return invoke<boolean>("has_rollback");
}

export function getLiveAccountStatus(): Promise<LiveAccountStatus> {
  return invoke<LiveAccountStatus>("get_live_account_status");
}

export function prepareAddAccount(force?: boolean): Promise<void> {
  return invoke<void>("prepare_add_account", { force: force ?? null });
}

export function pinProfile(id: string, pinned: boolean): Promise<ProfileMeta> {
  return invoke<ProfileMeta>("pin_profile", { id, pinned });
}

export function reorderProfiles(orderedIds: string[]): Promise<ProfileMeta[]> {
  return invoke<ProfileMeta[]>("reorder_profiles", { orderedIds });
}

export function pickExportVaultPath(): Promise<string | null> {
  return invoke<string | null>("pick_export_vault_path");
}

export function pickImportVaultPath(): Promise<string | null> {
  return invoke<string | null>("pick_import_vault_path");
}

export function exportVault(password: string, destPath: string): Promise<number> {
  return invoke<number>("export_vault", { password, destPath });
}

export function importVault(password: string, srcPath: string): Promise<ImportSummary> {
  return invoke<ImportSummary>("import_vault", { password, srcPath });
}

export function getUpdateState(): Promise<UpdateState> {
  return invoke<UpdateState>("get_update_state");
}

export function checkForUpdates(): Promise<UpdateState> {
  return invoke<UpdateState>("check_for_updates");
}

export function downloadAndInstallUpdate(): Promise<UpdateState> {
  return invoke<UpdateState>("download_and_install_update");
}

export function restartToUpdate(): Promise<void> {
  return invoke<void>("restart_to_update");
}

export function dismissWhatsNew(): Promise<void> {
  return invoke<void>("dismiss_whats_new");
}

export function isDevMode(): Promise<boolean> {
  return invoke<boolean>("is_dev_mode");
}

export function devPreviewUpdate(
  kind: "available" | "ready" | "install_failed" | "reset"
): Promise<UpdateState> {
  return invoke<UpdateState>("dev_preview_update", { kind });
}

export function devGetDiagnostics(): Promise<RuntimeSnapshot> {
  return invoke<RuntimeSnapshot>("dev_get_diagnostics");
}

export function devSetTraceEnabled(enabled: boolean): Promise<boolean> {
  return invoke<boolean>("dev_set_trace_enabled", { enabled });
}

export function devWriteRuntimeSnapshot(): Promise<RuntimeSnapshot> {
  return invoke<RuntimeSnapshot>("dev_write_runtime_snapshot");
}

export function devReloadSettings(): Promise<Settings> {
  return invoke<Settings>("dev_reload_settings");
}

export function devOpenDataFolder(): Promise<void> {
  return invoke<void>("dev_open_data_folder");
}

export function devOpenLogFile(): Promise<void> {
  return invoke<void>("dev_open_log_file");
}

export function devRestartApp(): Promise<void> {
  return invoke<void>("dev_restart_app");
}
