import "./styles/tokens.css";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  AntigravityProcessStatus,
  LiveAccountStatus,
  ProfileMeta,
  Settings,
  SwapNeedsForcePayload,
  ThemeMode,
  TrayLeftClick,
  TraySwapConfirmPayload,
  UpdateMode,
  UpdateState,
  captureCurrentAccount,
  checkForUpdates,
  deleteProfile,
  dismissWhatsNew,
  downloadAndInstallUpdate,
  exportVault,
  formatError,
  getActiveProfileId,
  getAntigravityStatus,
  getAppVersion,
  getLiveAccountStatus,
  getSettings,
  getUpdateState,
  hasRollback,
  importVault,
  listProfiles,
  pickExportVaultPath,
  pickImportVaultPath,
  pinProfile,
  prepareAddAccount,
  renameProfile,
  reorderProfiles,
  restartToUpdate,
  rollbackLastSwap,
  saveSettings,
  swapAccount,
} from "./lib/tauri";

const SWATCH_COLORS = ["#4f8cff", "#34c759", "#ff9f0a", "#ff453a", "#af52de", "#30b0c7"];

type Tab = "accounts" | "settings";

type ModalState =
  | { kind: "capture"; label: string; color: string; swapAfterSaveId?: string }
  | { kind: "rename"; id: string; label: string; color: string }
  | { kind: "delete"; id: string; label: string }
  | { kind: "force_swap"; id: string; label: string; pids: number[] }
  | { kind: "force_rollback"; pids: number[] }
  | {
      kind: "confirm_swap";
      id: string;
      label: string;
      unsavedEmail: string | null;
      antigravityRunning: boolean;
    }
  | {
      kind: "add_account";
      step: 1 | 2 | 3;
      previousTokenHash: string | null;
      saveLabel: string;
      saveColor: string;
      detectedEmail: string | null;
      needsForce?: boolean;
      pids?: number[];
    }
  | { kind: "export_vault"; destPath: string }
  | { kind: "import_vault"; srcPath: string };

interface AppState {
  tab: Tab;
  version: string;
  settings: Settings;
  profiles: ProfileMeta[];
  activeProfileId: string | null;
  liveStatus: LiveAccountStatus;
  status: AntigravityProcessStatus;
  rollbackAvailable: boolean;
  updateState: UpdateState;
  busy: boolean;
  recordingHotkey: boolean;
  draggedProfileId: string | null;
  banner: { kind: "info" | "error"; text: string } | null;
  modal: ModalState | null;
}

const state: AppState = {
  tab: "accounts",
  version: "0.1.0",
  settings: {
    theme: "system",
    auto_relaunch: true,
    close_to_tray: true,
    antigravity_exe_override: null,
    antigravity_appdata_override: null,
    graceful_close_timeout_ms: 8000,
    start_with_windows: false,
    tray_left_click: "menu",
    hotkey_enabled: false,
    global_hotkey: "Ctrl+Alt+Q",
    confirm_before_close: false,
    auto_force_close: false,
    include_cookies: false,
    update_mode: "notify_me",
    last_update_check_at: null,
    last_seen_version: null,
  },
  profiles: [],
  activeProfileId: null,
  liveStatus: {
    signed_in: false,
    masked_email: null,
    token_hash: null,
    active_profile_id: null,
  },
  status: { running: false, main_pids: [], language_server_pids: [] },
  rollbackAvailable: false,
  updateState: {
    configured: false,
    current_version: "0.1.0",
    status: "idle",
    mode: "notify_me",
    available_version: null,
    release_notes: null,
    progress_percent: null,
    last_checked_at: null,
    error: null,
    whats_new_version: null,
  },
  busy: false,
  recordingHotkey: false,
  draggedProfileId: null,
  banner: null,
  modal: null,
};

let addAccountPollTimer: number | null = null;

function stopAddAccountPolling(): void {
  if (addAccountPollTimer !== null) {
    window.clearInterval(addAccountPollTimer);
    addAccountPollTimer = null;
  }
}

function closeModal(): void {
  stopAddAccountPolling();
  state.modal = null;
  render();
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  return (
    target.tagName === "INPUT" ||
    target.tagName === "TEXTAREA" ||
    target.isContentEditable
  );
}

if (import.meta.env.PROD) {
  window.addEventListener(
    "contextmenu",
    (event) => {
      if (!isEditableTarget(event.target)) {
        event.preventDefault();
      }
    },
    true
  );

  window.addEventListener(
    "keydown",
    (event) => {
      const key = event.key.toUpperCase();
      const ctrlOrMeta = event.ctrlKey || event.metaKey;
      const blocked =
        key === "F12" ||
        key === "F5" ||
        (ctrlOrMeta && event.shiftKey && key === "I") ||
        (ctrlOrMeta && (key === "R" || key === "P"));
      if (blocked) {
        event.preventDefault();
      }
    },
    true
  );
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function formatLastUsed(unixSecs: number): string {
  if (!unixSecs) return "Never";
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - unixSecs);
  if (diff < 60) return "Just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return `${Math.floor(diff / 86400)}d ago`;
}

function applyTheme(theme: ThemeMode): void {
  document.documentElement.dataset.theme = theme;
}

async function refreshAll(): Promise<void> {
  try {
    const [version, settings, profiles, activeProfileId, liveStatus, status, rollbackAvailable, updateState] =
      await Promise.all([
        getAppVersion(),
        getSettings(),
        listProfiles(),
        getActiveProfileId(),
        getLiveAccountStatus(),
        getAntigravityStatus(),
        hasRollback(),
        getUpdateState(),
      ]);
    state.version = version;
    state.settings = settings;
    state.profiles = profiles;
    state.activeProfileId = activeProfileId;
    state.liveStatus = liveStatus;
    state.status = status;
    state.rollbackAvailable = rollbackAvailable;
    state.updateState = updateState;
    applyTheme(settings.theme);
  } catch (err) {
    state.banner = { kind: "error", text: formatError(err).message };
  }
  render();
}

async function performSwap(
  id: string,
  forceClose: boolean,
  skipGuards = false
): Promise<void> {
  const profile = state.profiles.find((p) => p.id === id);
  const label = profile?.label ?? "account";

  if (!forceClose && !skipGuards) {
    const unsavedEmail =
      state.liveStatus.signed_in && !state.liveStatus.active_profile_id
        ? (state.liveStatus.masked_email ?? "current account")
        : null;
    const antigravityRunning = state.settings.confirm_before_close && state.status.running;
    if (unsavedEmail !== null || antigravityRunning) {
      state.modal = {
        kind: "confirm_swap",
        id,
        label,
        unsavedEmail,
        antigravityRunning,
      };
      render();
      return;
    }
  }

  state.busy = true;
  state.banner = null;
  render();

  try {
    await swapAccount(id, forceClose);
    state.modal = null;
    state.banner = { kind: "info", text: `Switched to "${label}".` };
    await refreshAll();
  } catch (err) {
    const parsed = formatError(err);
    if (parsed.code === "ProcessStillRunning" && !forceClose) {
      state.modal = {
        kind: "force_swap",
        id,
        label,
        pids: parsed.pids ?? [],
      };
    } else {
      state.banner = { kind: "error", text: parsed.message };
    }
  } finally {
    state.busy = false;
    render();
  }
}

async function performRollback(forceClose: boolean): Promise<void> {
  state.busy = true;
  state.banner = null;
  render();

  try {
    await rollbackLastSwap(forceClose);
    state.modal = null;
    state.banner = { kind: "info", text: "Restored previous account snapshot." };
    await refreshAll();
  } catch (err) {
    const parsed = formatError(err);
    if (parsed.code === "ProcessStillRunning" && !forceClose) {
      state.modal = {
        kind: "force_rollback",
        pids: parsed.pids ?? [],
      };
    } else {
      state.banner = { kind: "error", text: parsed.message };
    }
  } finally {
    state.busy = false;
    render();
  }
}

async function updateSettingsPatch(patch: Partial<Settings>): Promise<void> {
  const next: Settings = { ...state.settings, ...patch };
  state.busy = true;
  render();
  try {
    state.settings = await saveSettings(next);
    applyTheme(state.settings.theme);
    state.banner = null;
  } catch (err) {
    state.banner = { kind: "error", text: formatError(err).message };
  } finally {
    state.busy = false;
    render();
  }
}

async function startAddAccountStep2(force = false): Promise<void> {
  if (state.modal?.kind !== "add_account") return;
  const prevHash = state.modal.previousTokenHash;
  state.busy = true;
  state.banner = null;
  render();

  try {
    await prepareAddAccount(force);
    if (state.modal?.kind !== "add_account") return;
    state.modal = {
      ...state.modal,
      step: 2,
      needsForce: false,
      pids: undefined,
    };
    state.busy = false;
    render();

    stopAddAccountPolling();
    addAccountPollTimer = window.setInterval(() => {
      void (async () => {
        try {
          const live = await getLiveAccountStatus();
          state.liveStatus = live;
          const isNew =
            live.signed_in &&
            (!live.active_profile_id || (prevHash !== null && live.token_hash !== prevHash));
          if (isNew) {
            stopAddAccountPolling();
            if (state.modal?.kind === "add_account" && state.modal.step === 2) {
              state.modal = {
                ...state.modal,
                step: 3,
                detectedEmail: live.masked_email,
              };
              render();
            }
          }
        } catch {
          // Ignore transient poll errors while user signs in
        }
      })();
    }, 1500);
  } catch (err) {
    const parsed = formatError(err);
    if (parsed.code === "ProcessStillRunning" && !force && state.modal?.kind === "add_account") {
      state.modal = {
        ...state.modal,
        step: 2,
        needsForce: true,
        pids: parsed.pids ?? [],
      };
    } else {
      state.banner = { kind: "error", text: parsed.message };
    }
    state.busy = false;
    render();
  }
}

function formatHotkeyEvent(event: KeyboardEvent): string | null {
  const rawKey = event.key;
  if (["Control", "Alt", "Shift", "Meta"].includes(rawKey)) {
    return null;
  }
  const parts: string[] = [];
  if (event.ctrlKey) parts.push("Ctrl");
  if (event.altKey) parts.push("Alt");
  if (event.shiftKey) parts.push("Shift");
  if (event.metaKey) parts.push("Win");
  if (parts.length === 0) return null;

  const upper = rawKey.length === 1 ? rawKey.toUpperCase() : rawKey;
  parts.push(upper);
  return parts.join("+");
}

function renderModal(): string {
  const m = state.modal;
  if (!m) return "";

  if (m.kind === "capture" || m.kind === "rename") {
    const isCapture = m.kind === "capture";
    const swatches = SWATCH_COLORS.map(
      (c) =>
        `<button type="button" class="swatch ${m.color === c ? "selected" : ""}" data-swatch="${c}" style="background:${c}" aria-label="Color ${c}"></button>`
    ).join("");
    return `
      <div class="modal-backdrop" data-action="close-modal">
        <form class="modal-card" id="profile-form">
          <h2 class="modal-title">${isCapture ? (m.swapAfterSaveId ? "Save Current Account & Swap" : "Save Current Account") : "Rename Account"}</h2>
          <div class="field-group">
            <label class="field-label" for="profile-label-input">Label</label>
            <input id="profile-label-input" class="text-input" type="text" maxlength="40" required value="${escapeHtml(m.label)}" placeholder="e.g. Work, Personal" />
          </div>
          <div class="field-group">
            <span class="field-label">Color Tag</span>
            <div class="swatches">${swatches}</div>
          </div>
          <div class="modal-actions">
            <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
            <button type="submit" class="btn btn-primary" ${state.busy ? "disabled" : ""}>${isCapture ? (m.swapAfterSaveId ? "Save & Swap" : "Save") : "Update"}</button>
          </div>
        </form>
      </div>
    `;
  }

  if (m.kind === "delete") {
    return `
      <div class="modal-backdrop" data-action="close-modal">
        <div class="modal-card">
          <h2 class="modal-title">Remove "${escapeHtml(m.label)}"?</h2>
          <p class="modal-body">This deletes the saved encrypted snapshot from AGY-QuickSwap. Your live Antigravity session is not affected.</p>
          <div class="modal-actions">
            <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
            <button type="button" class="btn btn-danger" data-action="confirm-delete" data-id="${escapeHtml(m.id)}" ${state.busy ? "disabled" : ""}>Delete</button>
          </div>
        </div>
      </div>
    `;
  }

  if (m.kind === "confirm_swap") {
    if (m.unsavedEmail) {
      const closeNote = m.antigravityRunning ? " Antigravity will also be closed to complete the swap." : "";
      return `
        <div class="modal-backdrop" data-action="close-modal">
          <div class="modal-card">
            <h2 class="modal-title">Save Current Account?</h2>
            <p class="modal-body">Your current account (${escapeHtml(m.unsavedEmail)}) isn't saved in your vault. Save it first or swap anyway?${closeNote}</p>
            <div class="modal-actions wrap">
              <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
              <button type="button" class="btn btn-danger" data-action="confirm-swap-skip-save" data-id="${escapeHtml(m.id)}" ${state.busy ? "disabled" : ""}>Swap Without Saving</button>
              <button type="button" class="btn btn-primary" data-action="confirm-save-and-swap" data-id="${escapeHtml(m.id)}" ${state.busy ? "disabled" : ""}>Save & Swap</button>
            </div>
          </div>
        </div>
      `;
    }
    return `
      <div class="modal-backdrop" data-action="close-modal">
        <div class="modal-card">
          <h2 class="modal-title">Close Antigravity & Switch?</h2>
          <p class="modal-body">Antigravity is currently running. Close Antigravity and switch to "${escapeHtml(m.label)}"?</p>
          <div class="modal-actions">
            <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
            <button type="button" class="btn btn-primary" data-action="confirm-swap-skip-save" data-id="${escapeHtml(m.id)}" ${state.busy ? "disabled" : ""}>Close & Switch</button>
          </div>
        </div>
      </div>
    `;
  }

  if (m.kind === "add_account") {
    if (m.step === 1) {
      const isUnsaved = state.liveStatus.signed_in && !state.liveStatus.active_profile_id;
      if (isUnsaved) {
        const email = state.liveStatus.masked_email ?? "current account";
        return `
          <div class="modal-backdrop" data-action="close-modal">
            <div class="modal-card">
              <h2 class="modal-title">Add New Account</h2>
              <p class="modal-body">Your current account (${escapeHtml(email)}) isn't saved yet. Save it before signing out, or continue without saving.</p>
              <div class="field-group">
                <label class="field-label" for="add-save-current-label">Label for current account (if saving)</label>
                <input id="add-save-current-label" class="text-input" type="text" maxlength="40" value="${escapeHtml(m.saveLabel)}" placeholder="e.g. Work, Personal" />
              </div>
              <div class="modal-actions wrap">
                <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
                <button type="button" class="btn" data-action="add-continue" ${state.busy ? "disabled" : ""}>Continue Without Saving</button>
                <button type="button" class="btn btn-primary" data-action="add-save-current-first" ${state.busy ? "disabled" : ""}>Save Current First</button>
              </div>
            </div>
          </div>
        `;
      }
      const closeWarning =
        state.settings.confirm_before_close && state.status.running
          ? " Antigravity will be closed and relaunched."
          : "";
      return `
        <div class="modal-backdrop" data-action="close-modal">
          <div class="modal-card">
            <h2 class="modal-title">Add New Account</h2>
            <p class="modal-body">Sign out &amp; launch Antigravity to sign in with a new account?${closeWarning}</p>
            <div class="modal-actions">
              <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
              <button type="button" class="btn btn-primary" data-action="add-continue" ${state.busy ? "disabled" : ""}>Continue</button>
            </div>
          </div>
        </div>
      `;
    }

    if (m.step === 2) {
      if (m.needsForce) {
        return `
          <div class="modal-backdrop" data-action="close-modal">
            <div class="modal-card">
              <h2 class="modal-title">Antigravity is Still Running</h2>
              <p class="modal-body">Graceful close timed out (PIDs: ${escapeHtml((m.pids ?? []).join(", ") || "unknown")}). Force-close Antigravity to sign out and add a new account?</p>
              <div class="modal-actions">
                <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
                <button type="button" class="btn btn-danger" data-action="add-force-continue" ${state.busy ? "disabled" : ""}>Force Close & Continue</button>
              </div>
            </div>
          </div>
        `;
      }
      return `
        <div class="modal-backdrop" data-action="close-modal">
          <div class="modal-card">
            <h2 class="modal-title">Sign In Inside Antigravity</h2>
            <div class="polling-row">
              <span class="spinner" aria-hidden="true"></span>
              <p class="modal-body">Waiting for you to sign in inside Antigravity…</p>
            </div>
            <div class="modal-actions">
              <button type="button" class="btn" data-action="close-modal">Cancel</button>
            </div>
          </div>
        </div>
      `;
    }

    const swatches = SWATCH_COLORS.map(
      (c) =>
        `<button type="button" class="swatch ${m.saveColor === c ? "selected" : ""}" data-add-swatch="${c}" style="background:${c}" aria-label="Color ${c}"></button>`
    ).join("");
    return `
      <div class="modal-backdrop" data-action="close-modal">
        <form class="modal-card" id="add-account-save-form">
          <h2 class="modal-title">New Account Detected</h2>
          <p class="modal-body">New account detected (${escapeHtml(m.detectedEmail ?? "signed in")})! Give it a label to save it to your vault.</p>
          <div class="field-group">
            <label class="field-label" for="add-new-label-input">Label</label>
            <input id="add-new-label-input" class="text-input" type="text" maxlength="40" required value="${escapeHtml(m.saveLabel)}" placeholder="e.g. Work, Personal" />
          </div>
          <div class="field-group">
            <span class="field-label">Color Tag</span>
            <div class="swatches">${swatches}</div>
          </div>
          <div class="modal-actions">
            <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
            <button type="submit" class="btn btn-primary" ${state.busy ? "disabled" : ""}>Save Account</button>
          </div>
        </form>
      </div>
    `;
  }

  if (m.kind === "export_vault") {
    return `
      <div class="modal-backdrop" data-action="close-modal">
        <form class="modal-card" id="export-vault-form">
          <h2 class="modal-title">Export Encrypted Vault</h2>
          <p class="modal-body">Choose a password to encrypt your accounts into <code>.agyswap</code>.</p>
          <div class="field-group">
            <label class="field-label" for="export-password-input">Password</label>
            <input id="export-password-input" class="text-input" type="password" required minlength="4" autocomplete="new-password" placeholder="Enter export password" />
          </div>
          <div class="field-group">
            <label class="field-label" for="export-password-confirm">Confirm Password</label>
            <input id="export-password-confirm" class="text-input" type="password" required minlength="4" autocomplete="new-password" placeholder="Confirm password" />
          </div>
          <div class="modal-actions">
            <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
            <button type="submit" class="btn btn-primary" ${state.busy ? "disabled" : ""}>Export</button>
          </div>
        </form>
      </div>
    `;
  }

  if (m.kind === "import_vault") {
    return `
      <div class="modal-backdrop" data-action="close-modal">
        <form class="modal-card" id="import-vault-form">
          <h2 class="modal-title">Import Encrypted Vault</h2>
          <p class="modal-body">Enter the password used to encrypt this <code>.agyswap</code> file.</p>
          <div class="field-group">
            <label class="field-label" for="import-password-input">Password</label>
            <input id="import-password-input" class="text-input" type="password" required autocomplete="current-password" placeholder="Enter vault password" />
          </div>
          <div class="modal-actions">
            <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
            <button type="submit" class="btn btn-primary" ${state.busy ? "disabled" : ""}>Import</button>
          </div>
        </form>
      </div>
    `;
  }

  const isSwap = m.kind === "force_swap";
  return `
    <div class="modal-backdrop" data-action="close-modal">
      <div class="modal-card">
        <h2 class="modal-title">Antigravity is Still Running</h2>
        <p class="modal-body">Graceful close timed out (PIDs: ${escapeHtml(m.pids.join(", ") || "unknown")}). Force-close Antigravity to continue ${isSwap ? `switching to "${escapeHtml(m.label)}"` : "rolling back"}?</p>
        <div class="modal-actions">
          <button type="button" class="btn" data-action="close-modal" ${state.busy ? "disabled" : ""}>Cancel</button>
          <button type="button" class="btn btn-danger" data-action="${isSwap ? "confirm-force-swap" : "confirm-force-rollback"}" ${isSwap ? `data-id="${escapeHtml(m.id)}"` : ""} ${state.busy ? "disabled" : ""}>Force Close & Continue</button>
        </div>
      </div>
    </div>
  `;
}

function renderAccountsView(): string {
  const showUnsavedBanner = state.liveStatus.signed_in && !state.liveStatus.active_profile_id;
  const unsavedBannerHtml = showUnsavedBanner
    ? `
      <div class="unsaved-banner">
        <span class="unsaved-banner-text">Current account (${escapeHtml(state.liveStatus.masked_email ?? "signed in")}) isn't saved yet</span>
        <button type="button" class="btn btn-primary" data-action="open-capture" ${state.busy ? "disabled" : ""}>Save Now</button>
      </div>
    `
    : "";

  const listHtml =
    state.profiles.length === 0
      ? `
        <div class="empty-card">
          <p class="empty-title">No saved accounts yet</p>
          <p class="empty-sub">Sign in to Antigravity Desktop, then save your current account or add a new one below.</p>
        </div>
      `
      : state.profiles
          .map((p) => {
            const isActive = state.activeProfileId === p.id;
            return `
              <article class="profile-card ${isActive ? "is-active" : ""} ${p.pinned ? "is-pinned" : ""}" draggable="true" data-profile-id="${escapeHtml(p.id)}">
                <div class="profile-main">
                  <span class="drag-handle" title="Drag to reorder" aria-hidden="true">⋮⋮</span>
                  <span class="profile-dot" style="background:${escapeHtml(p.color)}"></span>
                  <div class="profile-text">
                    <div class="profile-label-row">
                      <span class="profile-label">${escapeHtml(p.label)}</span>
                      ${isActive ? `<span class="badge-active">Active</span>` : ""}
                      ${p.pinned ? `<span class="badge-pinned">Pinned</span>` : ""}
                    </div>
                    <div class="profile-meta">${escapeHtml(p.masked_email)} · ${formatLastUsed(p.last_used_at)}</div>
                  </div>
                </div>
                <div class="profile-actions">
                  ${
                    isActive
                      ? ""
                      : `<button type="button" class="btn btn-primary" data-action="swap" data-id="${escapeHtml(p.id)}" ${state.busy ? "disabled" : ""}>Switch</button>`
                  }
                  <button type="button" class="btn btn-ghost pin-btn ${p.pinned ? "pinned" : ""}" data-action="toggle-pin" data-id="${escapeHtml(p.id)}" title="${p.pinned ? "Unpin account" : "Pin account to top"}" aria-label="${p.pinned ? "Unpin" : "Pin"}" ${state.busy ? "disabled" : ""}>${p.pinned ? "★" : "☆"}</button>
                  <button type="button" class="btn btn-ghost" data-action="open-rename" data-id="${escapeHtml(p.id)}" ${state.busy ? "disabled" : ""}>Edit</button>
                  <button type="button" class="btn btn-ghost danger" data-action="open-delete" data-id="${escapeHtml(p.id)}" ${state.busy ? "disabled" : ""}>Delete</button>
                </div>
              </article>
            `;
          })
          .join("");

  return `
    <section class="content-scroll">
      ${unsavedBannerHtml}
      ${listHtml}
    </section>
    <footer class="footer-bar">
      <button type="button" class="btn" data-action="open-capture" ${state.busy ? "disabled" : ""}>+ Save Current Account</button>
      <button type="button" class="btn btn-primary" data-action="open-add-account" ${state.busy ? "disabled" : ""}>+ Add New Account</button>
    </footer>
  `;
}

function renderUpdateStatusBox(): string {
  const u = state.updateState;
  if (!u.configured && u.status === "idle" && !u.error) {
    return `
      <div class="update-status-box">
        <div class="update-status-head">
          <span>Updater inactive</span>
          <span class="badge">Awaiting repo &amp; signing key</span>
        </div>
        <div class="setting-desc">Configure a public GitHub Releases endpoint and signing public key to enable updates.</div>
      </div>
    `;
  }

  if (u.status === "idle" && !u.error) return "";

  const statusLabels: Record<UpdateState["status"], string> = {
    idle: "Idle",
    checking: "Checking for updates…",
    up_to_date: "You're up to date",
    available: `Update available: v${escapeHtml(u.available_version ?? "")}`,
    downloading: `Downloading v${escapeHtml(u.available_version ?? "")}… ${u.progress_percent ?? 0}%`,
    ready: `Ready to install v${escapeHtml(u.available_version ?? "")}`,
    installing: "Installing update…",
    installed: "Update installed — restart to finish",
    install_failed: "Update failed",
  };

  const actionBtn =
    u.status === "available"
      ? `<button type="button" class="btn-primary" data-action="install-update">Download &amp; Install</button>`
      : u.status === "ready" || u.status === "installed"
        ? `<button type="button" class="btn-primary" data-action="restart-to-update">Restart to update</button>`
        : u.status === "install_failed"
          ? `<button type="button" class="btn" data-action="check-updates">Retry</button>`
          : "";

  const progressBar =
    u.status === "downloading"
      ? `<div class="update-progress-track"><div class="update-progress-fill" style="width:${u.progress_percent ?? 0}%"></div></div>`
      : "";

  const notesHtml = u.release_notes
    ? `<pre class="update-notes">${escapeHtml(u.release_notes)}</pre>`
    : "";

  const errorHtml = u.error
    ? `<div class="setting-desc">${escapeHtml(u.error)}</div>`
    : "";

  return `
    <div class="update-status-box">
      <div class="update-status-head">
        <strong>${statusLabels[u.status]}</strong>
        ${actionBtn}
      </div>
      ${progressBar}
      ${notesHtml}
      ${errorHtml}
    </div>
  `;
}

function renderSettingsView(): string {
  const s = state.settings;
  const themeBtn = (mode: ThemeMode, label: string) =>
    `<button type="button" class="seg-btn ${s.theme === mode ? "active" : ""}" data-action="set-theme" data-theme-val="${mode}" ${state.busy ? "disabled" : ""}>${label}</button>`;

  return `
    <section class="content-scroll">
      <div class="settings-card">
        <div class="setting-section-label">Appearance &amp; Behavior</div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Theme</div>
            <div class="setting-desc">Syncs live with the tray menu</div>
          </div>
          <div class="segmented">
            ${themeBtn("system", "System")}
            ${themeBtn("dark", "Dark")}
            ${themeBtn("light", "Light")}
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Auto-relaunch Antigravity</div>
            <div class="setting-desc">Reopen Antigravity Desktop after switching</div>
          </div>
          <label class="toggle">
            <input type="checkbox" data-setting-toggle="auto_relaunch" ${s.auto_relaunch ? "checked" : ""} ${state.busy ? "disabled" : ""} />
            <span class="toggle-slider"></span>
          </label>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Close to tray</div>
            <div class="setting-desc">Keep tray quick-switcher running when closed</div>
          </div>
          <label class="toggle">
            <input type="checkbox" data-setting-toggle="close_to_tray" ${s.close_to_tray ? "checked" : ""} ${state.busy ? "disabled" : ""} />
            <span class="toggle-slider"></span>
          </label>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Confirm before closing Antigravity</div>
            <div class="setting-desc">Prompt before closing a running Antigravity session</div>
          </div>
          <label class="toggle">
            <input type="checkbox" data-setting-toggle="confirm_before_close" ${s.confirm_before_close ? "checked" : ""} ${state.busy ? "disabled" : ""} />
            <span class="toggle-slider"></span>
          </label>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Auto force-close on timeout</div>
            <div class="setting-desc">Automatically terminate lingering Antigravity processes if graceful close times out</div>
          </div>
          <label class="toggle">
            <input type="checkbox" data-setting-toggle="auto_force_close" ${s.auto_force_close ? "checked" : ""} ${state.busy ? "disabled" : ""} />
            <span class="toggle-slider"></span>
          </label>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Include Network\\Cookies in snapshots</div>
            <div class="setting-desc">Optional: preserve embedded webview cookie state across swaps</div>
          </div>
          <label class="toggle">
            <input type="checkbox" data-setting-toggle="include_cookies" ${s.include_cookies ? "checked" : ""} ${state.busy ? "disabled" : ""} />
            <span class="toggle-slider"></span>
          </label>
        </div>
      </div>

      <div class="settings-card">
        <div class="setting-section-label">Startup, Tray &amp; Hotkey</div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Start with Windows (Minimized to Tray)</div>
            <div class="setting-desc">Launch automatically in the background on sign-in</div>
          </div>
          <label class="toggle">
            <input type="checkbox" data-setting-toggle="start_with_windows" ${s.start_with_windows ? "checked" : ""} ${state.busy ? "disabled" : ""} />
            <span class="toggle-slider"></span>
          </label>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Left-click tray behavior</div>
            <div class="setting-desc">Action when left-clicking the tray icon</div>
          </div>
          <select class="select-input" data-setting-select="tray_left_click" ${state.busy ? "disabled" : ""}>
            <option value="menu" ${s.tray_left_click === "menu" ? "selected" : ""}>Open Quick-Swap Menu</option>
            <option value="manager" ${s.tray_left_click === "manager" ? "selected" : ""}>Open Manager Window</option>
          </select>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Global hotkey</div>
            <div class="setting-desc">Open the quick-swap menu at your cursor</div>
          </div>
          <label class="toggle">
            <input type="checkbox" data-setting-toggle="hotkey_enabled" ${s.hotkey_enabled ? "checked" : ""} ${state.busy ? "disabled" : ""} />
            <span class="toggle-slider"></span>
          </label>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Shortcut</div>
            <div class="setting-desc">e.g. Ctrl+Alt+Q</div>
          </div>
          <div class="hotkey-row">
            <input
              id="global-hotkey-input"
              class="text-input hotkey-input ${state.recordingHotkey ? "recording" : ""}"
              type="text"
              value="${escapeHtml(state.recordingHotkey ? "Press keys…" : s.global_hotkey)}"
              ${state.recordingHotkey ? "readonly" : ""}
              ${state.busy ? "disabled" : ""}
            />
            <button type="button" class="btn" data-action="record-hotkey" ${state.busy ? "disabled" : ""}>${state.recordingHotkey ? "Cancel" : "Record"}</button>
          </div>
        </div>
      </div>

      <div class="settings-card">
        <div class="setting-section-label">Updates</div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Current version: v${escapeHtml(state.updateState.current_version)}</div>
            <div class="setting-desc">
              ${
                state.updateState.last_checked_at
                  ? `Last checked ${escapeHtml(formatLastUsed(state.updateState.last_checked_at))}`
                  : "Never checked"
              }
              · Checks public GitHub Releases over HTTPS (default: Notify me)
            </div>
          </div>
          <button
            type="button"
            class="btn"
            data-action="check-updates"
            ${state.busy || state.updateState.status === "checking" || state.updateState.status === "downloading" ? "disabled" : ""}
          >
            ${state.updateState.status === "checking" ? "Checking…" : "Check for updates"}
          </button>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Update mode</div>
            <div class="setting-desc">Choose when updates are checked and installed</div>
          </div>
          <select class="select-input" data-setting-select="update_mode" ${state.busy ? "disabled" : ""}>
            <option value="off" ${s.update_mode === "off" ? "selected" : ""}>Off</option>
            <option value="notify_me" ${s.update_mode === "notify_me" ? "selected" : ""}>Notify me</option>
            <option value="automatic" ${s.update_mode === "automatic" ? "selected" : ""}>Automatic</option>
          </select>
        </div>
        ${renderUpdateStatusBox()}
      </div>

      <div class="settings-card">
        <div class="setting-section-label">Vault Portability (.agyswap)</div>
        <div class="setting-desc">Export or import all saved accounts in a password-encrypted archive.</div>
        <div class="portability-actions">
          <button type="button" class="btn" data-action="open-export-vault" ${state.busy || state.profiles.length === 0 ? "disabled" : ""}>Export Encrypted Vault</button>
          <button type="button" class="btn" data-action="open-import-vault" ${state.busy ? "disabled" : ""}>Import Encrypted Vault</button>
        </div>
      </div>

      <form class="settings-card" id="paths-form">
        <div class="field-group">
          <label class="field-label" for="exe-override">Antigravity.exe Override (optional)</label>
          <input id="exe-override" class="text-input" type="text" value="${escapeHtml(s.antigravity_exe_override ?? "")}" placeholder="Default (%LOCALAPPDATA%\\Programs\\antigravity\\Antigravity.exe)" />
        </div>
        <div class="field-group">
          <label class="field-label" for="appdata-override">Antigravity AppData Override (optional)</label>
          <input id="appdata-override" class="text-input" type="text" value="${escapeHtml(s.antigravity_appdata_override ?? "")}" placeholder="Default (%APPDATA%\\Antigravity)" />
        </div>
        <div class="modal-actions">
          <button type="button" class="btn" data-action="reset-paths" ${state.busy ? "disabled" : ""}>Reset</button>
          <button type="submit" class="btn btn-primary" ${state.busy ? "disabled" : ""}>Save Paths</button>
        </div>
      </form>

      <div class="settings-card">
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-title">Recovery</div>
            <div class="setting-desc">Restore state captured before the last swap</div>
          </div>
          <button type="button" class="btn btn-danger" data-action="rollback" ${state.busy || !state.rollbackAvailable ? "disabled" : ""}>Rollback Last Swap</button>
        </div>
      </div>
    </section>
  `;
}

function render(): void {
  const root = document.getElementById("app");
  if (!root) return;

  const activeProfile = state.profiles.find((p) => p.id === state.activeProfileId);
  const statusSummary = state.status.running
    ? `Antigravity running${activeProfile ? ` · ${activeProfile.label}` : ""}`
    : `Antigravity idle${activeProfile ? ` · ${activeProfile.label}` : ""}`;

  const bannerHtml = state.banner
    ? `
      <div class="banner ${state.banner.kind}">
        <span>${escapeHtml(state.banner.text)}</span>
        <button type="button" class="btn-ghost" data-action="dismiss-banner" aria-label="Dismiss">✕</button>
      </div>
    `
    : "";

  const whatsNewHtml = state.updateState.whats_new_version
    ? `
      <div class="banner info">
        <span>Updated to v${escapeHtml(state.updateState.whats_new_version)}!</span>
        <button type="button" class="btn-ghost" data-action="dismiss-whats-new">Dismiss</button>
      </div>
    `
    : "";

  root.innerHTML = `
    <main class="app-shell">
      <div class="titlebar" data-tauri-drag-region>
        <div class="titlebar-left" data-tauri-drag-region>
          <span class="titlebar-mark" aria-hidden="true" data-tauri-drag-region>
            <span class="mark-bar top"></span>
            <span class="mark-bar bottom"></span>
          </span>
          <span class="titlebar-title" data-tauri-drag-region>AGY-QuickSwap</span>
          <span class="app-version" data-tauri-drag-region>v${escapeHtml(state.version)}</span>
        </div>
        <div class="titlebar-controls">
          <button type="button" class="titlebar-btn" data-action="win-minimize" aria-label="Minimize" title="Minimize">
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M1 5h8" stroke="currentColor" stroke-width="1.2"/></svg>
          </button>
          <button type="button" class="titlebar-btn" data-action="win-maximize" aria-label="Maximize" title="Maximize">
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><rect x="1.5" y="1.5" width="7" height="7" stroke="currentColor" stroke-width="1.2"/></svg>
          </button>
          <button type="button" class="titlebar-btn close" data-action="win-close" aria-label="Close" title="Close">
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M2 2l6 6M8 2L2 8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>
          </button>
        </div>
      </div>

      <div class="app-body">
      <header class="app-header">
        <div class="brand-group">
          <h1 class="app-title">${state.tab === "accounts" ? "Accounts" : "Settings"}</h1>
        </div>
        <nav class="segmented" aria-label="Views">
          <button type="button" class="seg-btn ${state.tab === "accounts" ? "active" : ""}" data-action="tab" data-tab="accounts">Accounts</button>
          <button type="button" class="seg-btn ${state.tab === "settings" ? "active" : ""}" data-action="tab" data-tab="settings">Settings</button>
        </nav>
      </header>

      <div class="status-bar">
        <div class="status-left">
          <span class="dot ${state.status.running ? "ok" : ""}"></span>
          <span class="status-text">${escapeHtml(statusSummary)}</span>
        </div>
        <button type="button" class="btn-ghost" data-action="refresh" ${state.busy ? "disabled" : ""}>Refresh</button>
      </div>

      ${whatsNewHtml}
      ${bannerHtml}
      ${state.tab === "accounts" ? renderAccountsView() : renderSettingsView()}
      ${renderModal()}
      </div>
    </main>
  `;

  if (state.modal && (state.modal.kind === "capture" || state.modal.kind === "rename")) {
    const input = document.getElementById("profile-label-input") as HTMLInputElement | null;
    input?.focus();
    input?.select();
  } else if (state.modal?.kind === "add_account" && state.modal.step === 3) {
    const input = document.getElementById("add-new-label-input") as HTMLInputElement | null;
    input?.focus();
    input?.select();
  } else if (state.modal?.kind === "export_vault") {
    const input = document.getElementById("export-password-input") as HTMLInputElement | null;
    input?.focus();
  } else if (state.modal?.kind === "import_vault") {
    const input = document.getElementById("import-password-input") as HTMLInputElement | null;
    input?.focus();
  }
}

function wireEvents(): void {
  const root = document.getElementById("app");
  if (!root) return;

  root.addEventListener("click", (event) => {
    const target = event.target as HTMLElement | null;
    if (!target) return;

    const swatchEl = target.closest<HTMLElement>("[data-swatch]");
    if (swatchEl && state.modal && (state.modal.kind === "capture" || state.modal.kind === "rename")) {
      const labelInput = document.getElementById("profile-label-input") as HTMLInputElement | null;
      if (labelInput) state.modal.label = labelInput.value;
      state.modal.color = swatchEl.dataset.swatch ?? SWATCH_COLORS[0];
      render();
      return;
    }

    const addSwatchEl = target.closest<HTMLElement>("[data-add-swatch]");
    if (addSwatchEl && state.modal?.kind === "add_account") {
      const labelInput = document.getElementById("add-new-label-input") as HTMLInputElement | null;
      if (labelInput) state.modal.saveLabel = labelInput.value;
      state.modal.saveColor = addSwatchEl.dataset.addSwatch ?? SWATCH_COLORS[0];
      render();
      return;
    }

    const actionEl = target.closest<HTMLElement>("[data-action]");
    if (!actionEl) return;

    if (actionEl.classList.contains("modal-backdrop") && target !== actionEl) {
      return;
    }

    const action = actionEl.dataset.action;
    if (action === "win-minimize") {
      void getCurrentWindow().minimize();
    } else if (action === "win-maximize") {
      void getCurrentWindow().toggleMaximize();
    } else if (action === "win-close") {
      void getCurrentWindow().close();
    } else if (action === "tab") {
      state.tab = (actionEl.dataset.tab as Tab) ?? "accounts";
      state.recordingHotkey = false;
      render();
    } else if (action === "refresh") {
      void refreshAll();
    } else if (action === "dismiss-banner") {
      state.banner = null;
      render();
    } else if (action === "close-modal") {
      if (!state.busy) {
        closeModal();
      }
    } else if (action === "open-capture") {
      state.modal = { kind: "capture", label: "", color: SWATCH_COLORS[0] };
      render();
    } else if (action === "open-add-account") {
      state.modal = {
        kind: "add_account",
        step: 1,
        previousTokenHash: state.liveStatus.token_hash,
        saveLabel: "",
        saveColor: SWATCH_COLORS[0],
        detectedEmail: null,
      };
      render();
    } else if (action === "add-continue") {
      void startAddAccountStep2(false);
    } else if (action === "add-force-continue") {
      void startAddAccountStep2(true);
    } else if (action === "add-save-current-first") {
      const input = document.getElementById("add-save-current-label") as HTMLInputElement | null;
      const label = input?.value.trim() ?? "";
      if (!label) {
        input?.focus();
        return;
      }
      void (async () => {
        state.busy = true;
        render();
        try {
          await captureCurrentAccount(label, SWATCH_COLORS[0]);
          await startAddAccountStep2(false);
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
          state.busy = false;
          render();
        }
      })();
    } else if (action === "open-rename") {
      const p = state.profiles.find((item) => item.id === actionEl.dataset.id);
      if (p) {
        state.modal = { kind: "rename", id: p.id, label: p.label, color: p.color };
        render();
      }
    } else if (action === "open-delete") {
      const p = state.profiles.find((item) => item.id === actionEl.dataset.id);
      if (p) {
        state.modal = { kind: "delete", id: p.id, label: p.label };
        render();
      }
    } else if (action === "confirm-delete" && actionEl.dataset.id) {
      const id = actionEl.dataset.id;
      void (async () => {
        state.busy = true;
        render();
        try {
          await deleteProfile(id);
          state.modal = null;
          await refreshAll();
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
        } finally {
          state.busy = false;
          render();
        }
      })();
    } else if (action === "toggle-pin" && actionEl.dataset.id) {
      const id = actionEl.dataset.id;
      const profile = state.profiles.find((p) => p.id === id);
      if (profile) {
        void (async () => {
          state.busy = true;
          render();
          try {
            await pinProfile(id, !profile.pinned);
            await refreshAll();
          } catch (err) {
            state.banner = { kind: "error", text: formatError(err).message };
          } finally {
            state.busy = false;
            render();
          }
        })();
      }
    } else if (action === "swap" && actionEl.dataset.id) {
      void performSwap(actionEl.dataset.id, false);
    } else if (action === "confirm-swap-skip-save" && actionEl.dataset.id) {
      void performSwap(actionEl.dataset.id, false, true);
    } else if (action === "confirm-save-and-swap" && actionEl.dataset.id) {
      state.modal = {
        kind: "capture",
        label: "",
        color: SWATCH_COLORS[0],
        swapAfterSaveId: actionEl.dataset.id,
      };
      render();
    } else if (action === "confirm-force-swap" && actionEl.dataset.id) {
      void performSwap(actionEl.dataset.id, true, true);
    } else if (action === "rollback") {
      void performRollback(false);
    } else if (action === "confirm-force-rollback") {
      void performRollback(true);
    } else if (action === "set-theme") {
      const mode = actionEl.dataset.themeVal as ThemeMode | undefined;
      if (mode) void updateSettingsPatch({ theme: mode });
    } else if (action === "record-hotkey") {
      state.recordingHotkey = !state.recordingHotkey;
      render();
    } else if (action === "check-updates") {
      void (async () => {
        try {
          state.updateState = await checkForUpdates();
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
        }
        render();
      })();
    } else if (action === "install-update") {
      void (async () => {
        try {
          state.updateState = await downloadAndInstallUpdate();
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
        }
        render();
      })();
    } else if (action === "restart-to-update") {
      void restartToUpdate();
    } else if (action === "dismiss-whats-new") {
      void (async () => {
        await dismissWhatsNew();
        state.updateState = { ...state.updateState, whats_new_version: null };
        render();
      })();
    } else if (action === "open-export-vault") {
      void (async () => {
        try {
          const destPath = await pickExportVaultPath();
          if (destPath) {
            state.modal = { kind: "export_vault", destPath };
            render();
          }
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
          render();
        }
      })();
    } else if (action === "open-import-vault") {
      void (async () => {
        try {
          const srcPath = await pickImportVaultPath();
          if (srcPath) {
            state.modal = { kind: "import_vault", srcPath };
            render();
          }
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
          render();
        }
      })();
    } else if (action === "reset-paths") {
      void updateSettingsPatch({
        antigravity_exe_override: null,
        antigravity_appdata_override: null,
      });
    }
  });

  root.addEventListener("change", (event) => {
    const target = event.target as HTMLInputElement | HTMLSelectElement | null;
    if (!target) return;

    if (target.id === "global-hotkey-input" && !state.recordingHotkey) {
      const value = target.value.trim();
      if (value) {
        void updateSettingsPatch({ global_hotkey: value });
      }
      return;
    }

    const selectKey = target.dataset.settingSelect;
    if (selectKey === "tray_left_click") {
      void updateSettingsPatch({ tray_left_click: target.value as TrayLeftClick });
      return;
    } else if (selectKey === "update_mode") {
      void updateSettingsPatch({ update_mode: target.value as UpdateMode });
      return;
    }

    if (!(target instanceof HTMLInputElement)) return;
    const key = target.dataset.settingToggle;
    if (key === "auto_relaunch") {
      void updateSettingsPatch({ auto_relaunch: target.checked });
    } else if (key === "close_to_tray") {
      void updateSettingsPatch({ close_to_tray: target.checked });
    } else if (key === "confirm_before_close") {
      void updateSettingsPatch({ confirm_before_close: target.checked });
    } else if (key === "auto_force_close") {
      void updateSettingsPatch({ auto_force_close: target.checked });
    } else if (key === "include_cookies") {
      void updateSettingsPatch({ include_cookies: target.checked });
    } else if (key === "start_with_windows") {
      void updateSettingsPatch({ start_with_windows: target.checked });
    } else if (key === "hotkey_enabled") {
      void updateSettingsPatch({ hotkey_enabled: target.checked });
    }
  });

  root.addEventListener("submit", (event) => {
    event.preventDefault();
    const form = event.target as HTMLFormElement;
    if (form.id === "profile-form" && state.modal) {
      const input = document.getElementById("profile-label-input") as HTMLInputElement | null;
      const label = input?.value.trim() ?? "";
      if (!label) return;
      const modal = state.modal;
      void (async () => {
        state.busy = true;
        render();
        try {
          if (modal.kind === "capture") {
            await captureCurrentAccount(label, modal.color);
            if (modal.swapAfterSaveId) {
              state.modal = null;
              await refreshAll();
              await performSwap(modal.swapAfterSaveId, false, true);
              return;
            }
            state.banner = { kind: "info", text: `Saved "${label}".` };
          } else if (modal.kind === "rename") {
            await renameProfile(modal.id, label, modal.color);
            state.banner = { kind: "info", text: `Updated "${label}".` };
          }
          state.modal = null;
          await refreshAll();
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
        } finally {
          state.busy = false;
          render();
        }
      })();
    } else if (form.id === "add-account-save-form" && state.modal?.kind === "add_account") {
      const input = document.getElementById("add-new-label-input") as HTMLInputElement | null;
      const label = input?.value.trim() ?? "";
      if (!label) return;
      const color = state.modal.saveColor;
      void (async () => {
        state.busy = true;
        render();
        try {
          await captureCurrentAccount(label, color);
          closeModal();
          state.banner = { kind: "info", text: `Saved new account "${label}".` };
          await refreshAll();
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
        } finally {
          state.busy = false;
          render();
        }
      })();
    } else if (form.id === "export-vault-form" && state.modal?.kind === "export_vault") {
      const pw = (document.getElementById("export-password-input") as HTMLInputElement | null)?.value ?? "";
      const confirm = (document.getElementById("export-password-confirm") as HTMLInputElement | null)?.value ?? "";
      if (pw !== confirm) {
        state.banner = { kind: "error", text: "Export passwords do not match." };
        render();
        return;
      }
      const destPath = state.modal.destPath;
      void (async () => {
        state.busy = true;
        render();
        try {
          const count = await exportVault(pw, destPath);
          state.modal = null;
          state.banner = { kind: "info", text: `Exported ${count} account(s) to encrypted vault.` };
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
        } finally {
          state.busy = false;
          render();
        }
      })();
    } else if (form.id === "import-vault-form" && state.modal?.kind === "import_vault") {
      const pw = (document.getElementById("import-password-input") as HTMLInputElement | null)?.value ?? "";
      const srcPath = state.modal.srcPath;
      void (async () => {
        state.busy = true;
        render();
        try {
          const summary = await importVault(pw, srcPath);
          state.modal = null;
          state.banner = {
            kind: "info",
            text: `Imported ${summary.imported}, updated ${summary.updated}, skipped ${summary.skipped} account(s).`,
          };
          await refreshAll();
        } catch (err) {
          state.banner = { kind: "error", text: formatError(err).message };
        } finally {
          state.busy = false;
          render();
        }
      })();
    } else if (form.id === "paths-form") {
      const exe = (document.getElementById("exe-override") as HTMLInputElement | null)?.value.trim();
      const appdata = (document.getElementById("appdata-override") as HTMLInputElement | null)?.value.trim();
      void updateSettingsPatch({
        antigravity_exe_override: exe ? exe : null,
        antigravity_appdata_override: appdata ? appdata : null,
      });
    }
  });

  // HTML5 drag-and-drop reordering for profile cards
  root.addEventListener("dragstart", (event) => {
    const target = event.target as HTMLElement | null;
    const card = target?.closest<HTMLElement>(".profile-card[data-profile-id]");
    if (!card || state.busy) {
      event.preventDefault();
      return;
    }
    const id = card.dataset.profileId ?? null;
    state.draggedProfileId = id;
    card.classList.add("dragging");
    if (event.dataTransfer && id) {
      event.dataTransfer.effectAllowed = "move";
      event.dataTransfer.setData("text/plain", id);
    }
  });

  root.addEventListener("dragover", (event) => {
    if (!state.draggedProfileId) return;
    const target = event.target as HTMLElement | null;
    const card = target?.closest<HTMLElement>(".profile-card[data-profile-id]");
    if (!card) return;
    event.preventDefault();
    root.querySelectorAll(".profile-card.drag-over").forEach((el) => {
      if (el !== card) el.classList.remove("drag-over");
    });
    if (card.dataset.profileId !== state.draggedProfileId) {
      card.classList.add("drag-over");
    }
  });

  root.addEventListener("dragleave", (event) => {
    const target = event.target as HTMLElement | null;
    const card = target?.closest<HTMLElement>(".profile-card[data-profile-id]");
    card?.classList.remove("drag-over");
  });

  root.addEventListener("drop", (event) => {
    if (!state.draggedProfileId) return;
    event.preventDefault();
    const target = event.target as HTMLElement | null;
    const card = target?.closest<HTMLElement>(".profile-card[data-profile-id]");
    const fromId = state.draggedProfileId;
    const toId = card?.dataset.profileId;
    state.draggedProfileId = null;
    root.querySelectorAll(".profile-card.dragging, .profile-card.drag-over").forEach((el) => {
      el.classList.remove("dragging", "drag-over");
    });

    if (!toId || fromId === toId) return;
    const ids = state.profiles.map((p) => p.id);
    const fromIdx = ids.indexOf(fromId);
    const toIdx = ids.indexOf(toId);
    if (fromIdx === -1 || toIdx === -1) return;
    ids.splice(fromIdx, 1);
    ids.splice(toIdx, 0, fromId);

    void (async () => {
      state.busy = true;
      render();
      try {
        state.profiles = await reorderProfiles(ids);
      } catch (err) {
        state.banner = { kind: "error", text: formatError(err).message };
      } finally {
        state.busy = false;
        render();
      }
    })();
  });

  root.addEventListener("dragend", () => {
    state.draggedProfileId = null;
    root.querySelectorAll(".profile-card.dragging, .profile-card.drag-over").forEach((el) => {
      el.classList.remove("dragging", "drag-over");
    });
  });

  window.addEventListener("keydown", (event) => {
    if (state.recordingHotkey) {
      event.preventDefault();
      if (event.key === "Escape") {
        state.recordingHotkey = false;
        render();
        return;
      }
      const formatted = formatHotkeyEvent(event);
      if (formatted) {
        state.recordingHotkey = false;
        void updateSettingsPatch({ global_hotkey: formatted });
      }
      return;
    }

    if (event.key === "Escape" && state.modal && !state.busy) {
      closeModal();
    }
  });
}

async function bootstrap(): Promise<void> {
  wireEvents();
  await refreshAll();

  try {
    await listen("tray://state-changed", () => {
      void refreshAll();
    });
    await listen("vault-changed", () => {
      void refreshAll();
    });
    await listen<UpdateState>("update-state-changed", (event) => {
      state.updateState = event.payload;
      render();
    });
    await listen("tray://open-capture", () => {
      state.tab = "accounts";
      state.modal = { kind: "capture", label: "", color: SWATCH_COLORS[0] };
      render();
    });
    await listen("tray://open-settings", () => {
      state.tab = "settings";
      render();
    });
    await listen<SwapNeedsForcePayload>("tray://swap-needs-force", (event) => {
      const { id, pids } = event.payload;
      const profile = state.profiles.find((p) => p.id === id);
      state.tab = "accounts";
      state.modal = {
        kind: "force_swap",
        id,
        label: profile?.label ?? "account",
        pids,
      };
      render();
    });
    await listen<TraySwapConfirmPayload>("tray-swap-confirm", (event) => {
      const { target_id, target_label, unsaved_email, antigravity_running } = event.payload;
      state.tab = "accounts";
      state.modal = {
        kind: "confirm_swap",
        id: target_id,
        label: target_label,
        unsavedEmail: unsaved_email,
        antigravityRunning: antigravity_running,
      };
      render();
    });
  } catch {
    // Previewed outside Tauri
  }
}

void bootstrap();
