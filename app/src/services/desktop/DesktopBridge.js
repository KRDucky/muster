/**
 * Desktop integration boundary. UI code calls this interface only; it never touches
 * window.open, Notification, localStorage or Tauri APIs directly.
 * - BrowserBridge: runs in `npm run dev` / tests.
 * - TauriBridge: loaded when running inside Tauri (window.__TAURI_INTERNALS__ exists).
 */
export {};
