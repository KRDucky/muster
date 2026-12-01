import type { DesktopBridge } from './DesktopBridge';
/**
 * Tauri v2 implementation. Loaded lazily so the browser build never imports Tauri.
 * Required plugins (src-tauri/Cargo.toml): tauri-plugin-window-state, tauri-plugin-global-shortcut,
 * tauri-plugin-notification, tauri-plugin-store, tauri-plugin-stronghold (or keyring crate).
 * Items marked TODO need the corresponding plugin wired on the Rust side; they currently
 * fall back to the browser bridge so the app keeps working.
 */
export declare function createTauriBridge(): Promise<DesktopBridge>;
export declare const isTauri: () => boolean;
