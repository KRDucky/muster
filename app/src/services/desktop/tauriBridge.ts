import type { DesktopBridge } from './DesktopBridge';
import { browserBridge } from './browserBridge';

/**
 * Tauri v2 implementation. Loaded lazily so the browser build never imports Tauri.
 * Required plugins (src-tauri/Cargo.toml): tauri-plugin-window-state, tauri-plugin-global-shortcut,
 * tauri-plugin-notification, tauri-plugin-store, tauri-plugin-stronghold (or keyring crate).
 * Items marked TODO need the corresponding plugin wired on the Rust side; they currently
 * fall back to the browser bridge so the app keeps working.
 */
export async function createTauriBridge(): Promise<DesktopBridge> {
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  const { invoke } = await import('@tauri-apps/api/core');
  const win = getCurrentWindow();
  const ua = navigator.userAgent;
  const platform = ua.includes('Windows') ? 'windows' : ua.includes('Mac') ? 'macos' : 'linux';

  return {
    ...browserBridge,
    platform,
    isNative: true,
    window: {
      minimize: () => win.minimize(),
      toggleMaximize: () => win.toggleMaximize(),
      close: () => win.close(),
    },
    secrets: {
      get: (key) => invoke<string | null>('secret_get', { key }),
      set: (key, value) => invoke('secret_set', { key, value }),
      remove: (key) => invoke('secret_remove', { key }),
    },
    // TODO(tauri): notify -> @tauri-apps/plugin-notification; registerGlobalShortcut -> @tauri-apps/plugin-global-shortcut;
    // storage -> @tauri-apps/plugin-store; tray -> TrayIcon API.
  };
}

export const isTauri = (): boolean => typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
