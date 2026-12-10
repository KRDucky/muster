import type { DesktopBridge, OsTheme } from './DesktopBridge';

const mq = () => window.matchMedia('(prefers-color-scheme: light)');

/** Browser implementation used by the prototype and tests. Native-only features degrade gracefully. */
export const browserBridge: DesktopBridge = {
  platform: 'web',
  isNative: false,
  window: {
    async minimize() {},
    async toggleMaximize() {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await document.documentElement.requestFullscreen().catch(() => undefined);
    },
    async close() {},
    async openDetached() { return false; }, // caller falls back to a Dockview floating group
    async listMonitors() { return [{ index: 0, name: 'Display 1', width: window.screen.width, height: window.screen.height }]; },
  },
  async notify({ title, body }) {
    if (!('Notification' in window)) return;
    if (Notification.permission === 'default') await Notification.requestPermission();
    if (Notification.permission === 'granted') new Notification(title, { body });
  },
  async registerGlobalShortcut(accelerator, onDown, onUp) {
    // Browser fallback: only works while the window has focus.
    const key = accelerator.split('+').pop() ?? accelerator;
    const down = (e: KeyboardEvent) => { if (e.key === key && !e.repeat) onDown(); };
    const up = (e: KeyboardEvent) => { if (e.key === key) onUp?.(); };
    window.addEventListener('keydown', down);
    window.addEventListener('keyup', up);
    return () => { window.removeEventListener('keydown', down); window.removeEventListener('keyup', up); };
  },
  tray: { async setBadge() {}, async setVoiceState() {} },
  storage: {
    async get<T>(key: string) { const v = localStorage.getItem(key); return v ? (JSON.parse(v) as T) : null; },
    async set<T>(key: string, value: T) { localStorage.setItem(key, JSON.stringify(value)); },
    async remove(key) { localStorage.removeItem(key); },
  },
  /**
   * The web build has no keychain. Secrets persist in this origin's localStorage, so a
   * session survives closing the tab; the server access layer stores each token with its
   * expiry (7 days) and deletes it once that passes or on sign-out. Script running on this
   * origin could read it either way (sessionStorage is no safer against that).
   */
  secrets: {
    async get(key) { return localStorage.getItem(`secret:${key}`); },
    async set(key, value) { localStorage.setItem(`secret:${key}`, value); },
    async remove(key) { localStorage.removeItem(`secret:${key}`); },
  },
  osTheme: (): OsTheme => (mq().matches ? 'light' : 'dark'),
  onOsThemeChange(cb) {
    const m = mq();
    const h = () => cb(m.matches ? 'light' : 'dark');
    m.addEventListener('change', h);
    return () => m.removeEventListener('change', h);
  },
};
