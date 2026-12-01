import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import { bridgeStorage } from './storage';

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

export const useSettings = create<SettingsState>()(persist((set) => ({
  theme: 'system',
  accent: 'teal',
  density: 'comfortable',
  scale: 'auto',
  reducedMotion: false,
  colorblindSafe: false,
  compactConversations: false,
  gameMode: false,
  shortcuts: { palette: 'Ctrl+K', switcher: 'Ctrl+Shift+K', mute: 'Ctrl+Shift+M', deafen: 'Ctrl+Shift+D', customize: 'Ctrl+Shift+E', pushToTalk: '`' },
  set: (patch) => set(patch),
}), { name: 'muster.settings.v1', storage: createJSONStorage(() => bridgeStorage), version: 1 }));

export function resolveScale(scale: SettingsState['scale'], width: number): number {
  if (scale !== 'auto') return scale;
  if (width >= 3400) return 1.5;
  if (width >= 2400) return 1.25;
  return 1;
}
