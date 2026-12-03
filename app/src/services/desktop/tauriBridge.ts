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
  const { getCurrentWindow, availableMonitors } = await import('@tauri-apps/api/window');
  const { WebviewWindow } = await import('@tauri-apps/api/webviewWindow');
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
      async openDetached(req) {
        // The detached window loads the same bundle with ?panel=<label>; WorkspaceHost renders only that panel.
        const w = new WebviewWindow(req.label, { url: `index.html?detached=${encodeURIComponent(req.label)}`, title: req.title, width: req.width, height: req.height, decorations: false });
        return new Promise((resolve) => { w.once('tauri://created', () => resolve(true)); w.once('tauri://error', () => resolve(false)); });
      },
      async listMonitors() {
        const ms = await availableMonitors();
        return ms.map((m, index) => ({ index, name: m.name ?? `Display ${index + 1}`, width: m.size.width, height: m.size.height }));
      },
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
