/**
 * Desktop integration boundary. UI code calls this interface only; it never touches
 * window.open, Notification, localStorage or Tauri APIs directly.
 * - BrowserBridge: runs in `npm run dev` / tests.
 * - TauriBridge: loaded when running inside Tauri (window.__TAURI_INTERNALS__ exists).
 */
export type OsTheme = 'dark' | 'light';
export type Platform = 'windows' | 'macos' | 'linux' | 'web';
export interface DetachedWindowRequest {
    label: string;
    title: string;
    width: number;
    height: number;
    monitor?: number;
}
export interface DesktopBridge {
    readonly platform: Platform;
    readonly isNative: boolean;
    window: {
        minimize(): Promise<void>;
        toggleMaximize(): Promise<void>;
        close(): Promise<void>;
        /** Opens a native window for a detached panel; returns false when unsupported (browser). */
        openDetached(req: DetachedWindowRequest): Promise<boolean>;
        listMonitors(): Promise<{
            index: number;
            name: string;
            width: number;
            height: number;
        }[]>;
    };
    notify(n: {
        title: string;
        body: string;
        silent?: boolean;
    }): Promise<void>;
    /** Global shortcut that works while a game has focus (Tauri global-shortcut plugin). */
    registerGlobalShortcut(accelerator: string, onDown: () => void, onUp?: () => void): Promise<() => void>;
    tray: {
        setBadge(count: number): Promise<void>;
        setVoiceState(state: 'idle' | 'connected' | 'muted'): Promise<void>;
    };
    storage: {
        get<T>(key: string): Promise<T | null>;
        set<T>(key: string, value: T): Promise<void>;
        remove(key: string): Promise<void>;
    };
    /** OS keychain in Tauri (stronghold / keyring); sessionStorage in the browser prototype. */
    secrets: {
        get(key: string): Promise<string | null>;
        set(key: string, value: string): Promise<void>;
        remove(key: string): Promise<void>;
    };
    osTheme(): OsTheme;
    onOsThemeChange(cb: (t: OsTheme) => void): () => void;
}
