//! Tray icon badge and voice state. The tray is created by Tauri from the
//! `trayIcon` section of `tauri.conf.json` (id `main`); these commands only
//! update its title and tooltip.

use tauri::tray::TrayIcon;
use tauri::AppHandle;

const TRAY_ID: &str = "main";

fn tray(app: &AppHandle) -> Result<TrayIcon, String> {
    app.tray_by_id(TRAY_ID)
        .ok_or_else(|| "tray icon is not available".to_owned())
}

#[tauri::command]
pub fn tray_set_badge(app: AppHandle, count: Option<u64>) -> Result<(), String> {
    let tray = tray(&app)?;
    let badge = match count {
        Some(count) if count > 0 => Some(count.to_string()),
        _ => None,
    };
    tray.set_title(badge.as_deref())
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub fn tray_set_voice(app: AppHandle, state: String) -> Result<(), String> {
    let tray = tray(&app)?;
    let tooltip = match state.as_str() {
        "connected" => "Muster — connected",
        "muted" => "Muster — muted",
        _ => "Muster",
    };
    tray.set_tooltip(Some(tooltip))
        .map_err(|err| err.to_string())
}
