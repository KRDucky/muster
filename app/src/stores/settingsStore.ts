import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { AudioSettings, TransmitTarget } from '@/services/media';
import type { ConnectionTest } from '@/services/types';
import { bridgeStorage } from './storage';

export type Theme = 'system' | 'dark' | 'light' | 'oled' | 'contrast';
export type Accent = 'teal' | 'amber' | 'violet' | 'lime' | 'rose';
export type Density = 'compact' | 'comfortable' | 'spacious';

export type ShortcutId = 'palette' | 'mute' | 'deafen' | 'pushToTalk' | 'nextPanel' | 'previousPanel';

export const DEFAULT_TRANSMIT_TARGETS: TransmitTarget[] = [
  { id: 'tt-cmd', label: 'Command', target: { kind: 'room', roomId: 'cmd' }, hotkey: 'F13' },
  { id: 'tt-leads', label: 'Squad leads', target: { kind: 'role', roleId: 'officer' }, hotkey: 'F14' },
  { id: 'tt-air', label: 'Alpha + Bravo', target: { kind: 'group', label: 'Alpha + Bravo', roomIds: ['alpha', 'bravo'] }, hotkey: 'F15' },
  { id: 'tt-all', label: 'All nets (broadcast)', target: { kind: 'broadcast', channelId: 'fleet-comms' }, hotkey: 'Ctrl+F13' },
];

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
  /** Channels muted on this device: no unread count, only mentions. The server has no channel mute. */
  mutedChannels: Record<string, true>;
  shortcuts: Record<ShortcutId, string>;
  audio: AudioSettings;
  /** Tactical voice: saved targets, each bound to a hold-to-talk hotkey. */
  transmitTargets: TransmitTarget[];
  /** The last connection test per server, for the Automatic voice quality. */
  connectionTests: Record<string, ConnectionTest>;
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
  mutedChannels: {},
  shortcuts: { palette: 'Ctrl+K', mute: 'Ctrl+Shift+M', deafen: 'Ctrl+Shift+D', pushToTalk: '`', nextPanel: 'Ctrl+]', previousPanel: 'Ctrl+[' },
  audio: {
    inputDeviceId: 'default', outputDeviceId: 'default', mode: 'push-to-talk', activationThresholdDb: -45, profile: 'high', auto: true,
    processing: { noiseSuppression: true, echoCancellation: true, autoGain: false, noiseGate: false, noiseGateDb: -50, equalizer: false, compressor: false, limiter: true },
  },
  transmitTargets: DEFAULT_TRANSMIT_TARGETS,
  connectionTests: {},
  set: (patch) => set(patch),
}), {
  name: 'muster.settings.v1',
  storage: createJSONStorage(() => bridgeStorage),
  version: 2,
  // v1 had no audio settings or transmit targets. persist shallow-merges onto the defaults, so they fill in.
  migrate: (persisted) => persisted as SettingsState,
  // Shortcuts are one object: merge it too, so shortcuts added later get their defaults.
  merge: (persisted, current) => mergeSettings(persisted, current),
}));

export function resolveScale(scale: SettingsState['scale'], width: number): number {
  if (scale !== 'auto') return scale;
  if (width >= 3400) return 1.5;
  if (width >= 2400) return 1.25;
  return 1;
}

/** Saved settings over the defaults, one level deeper for shortcuts and audio (so audio settings added later, like `auto`, get their defaults). */
export function mergeSettings(persisted: unknown, current: SettingsState): SettingsState {
  const saved = (persisted ?? {}) as Partial<SettingsState>;
  // Only shortcuts that still exist: a removed one would show as an unlabelled row and still block its keys.
  const known = Object.fromEntries(Object.entries(saved.shortcuts ?? {}).filter(([id]) => id in current.shortcuts));
  return { ...current, ...saved, shortcuts: { ...current.shortcuts, ...known }, audio: { ...current.audio, ...saved.audio } };
}
