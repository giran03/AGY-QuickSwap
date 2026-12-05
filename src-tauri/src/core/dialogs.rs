use crate::error::AppError;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn run_ps_dialog(script: &str) -> Result<Option<String>, AppError> {
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-STA", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| AppError::Io(format!("failed to launch file dialog: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::Io(format!(
            "file dialog failed: {}",
            stderr.trim()
        )));
    }

    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if path.is_empty() {
        Ok(None)
    } else {
        Ok(Some(path))
    }
}

/// Opens a native Windows Save File dialog filtered to `.agyswap` vault archives.
pub fn pick_export_vault_path() -> Result<Option<String>, AppError> {
    let script = r#"
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.Application]::EnableVisualStyles()
$dlg = New-Object System.Windows.Forms.SaveFileDialog
$dlg.Title = 'Export Encrypted Vault'
$dlg.Filter = 'AGY-QuickSwap Vault (*.agyswap)|*.agyswap'
$dlg.DefaultExt = 'agyswap'
$dlg.FileName = 'agy-quickswap-vault.agyswap'
$dlg.AddExtension = $true
if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::Out.Write($dlg.FileName)
}
"#;
    run_ps_dialog(script)
}

/// Opens a native Windows Open File dialog filtered to `.agyswap` vault archives.
pub fn pick_import_vault_path() -> Result<Option<String>, AppError> {
    let script = r#"
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.Application]::EnableVisualStyles()
$dlg = New-Object System.Windows.Forms.OpenFileDialog
$dlg.Title = 'Import Encrypted Vault'
$dlg.Filter = 'AGY-QuickSwap Vault (*.agyswap)|*.agyswap|All files (*.*)|*.*'
$dlg.CheckFileExists = $true
if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::Out.Write($dlg.FileName)
}
"#;
    run_ps_dialog(script)
}
