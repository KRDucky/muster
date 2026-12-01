export type Theme = 'system' | 'dark' | 'light' | 'oled' | 'contrast';
export type Accent = 'teal' | 'amber' | 'violet' | 'lime' | 'rose';
export type Density = 'compact' | 'comfortable' | 'spacious';
export interface SettingsState {
    theme: Theme;
    accent: Accent;
    density: Density;
    /** 'auto' picks 1 / 1.25 / 1.5 from the window width (1080p / 1440p / 4K). */
    scale: number | 'auto';
    reducedMotion: boolean;
    colorblindSafe: boolean;
    compactConversations: boolean;
    gameMode: boolean;
    shortcuts: Record<'palette' | 'switcher' | 'mute' | 'deafen' | 'customize' | 'pushToTalk', string>;
    set: (patch: Partial<Omit<SettingsState, 'set'>>) => void;
}
export declare const useSettings: import("zustand").UseBoundStore<Omit<import("zustand").StoreApi<SettingsState>, "persist" | "setState"> & {
    setState(partial: Partial<SettingsState> | SettingsState | ((state: SettingsState) => Partial<SettingsState> | SettingsState), replace?: false | undefined): unknown;
    setState(state: SettingsState | ((state: SettingsState) => SettingsState), replace: true): unknown;
    persist: {
        setOptions: (options: Partial<import("zustand/middleware").PersistOptions<SettingsState, unknown, unknown>>) => void;
        clearStorage: () => void;
        rehydrate: () => Promise<void>;
        hasHydrated: () => boolean;
        onHydrate: (fn: (state: SettingsState) => void) => () => void;
        onFinishHydration: (fn: (state: SettingsState) => void) => () => void;
        getOptions: () => Partial<import("zustand/middleware").PersistOptions<SettingsState, unknown, unknown>>;
    };
}>;
export declare function resolveScale(scale: SettingsState['scale'], width: number): number;
