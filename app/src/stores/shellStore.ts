import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { Id } from '@/types/models';
import type { PresetId, ShellView } from '@/types/workspace';
import { isPresetId } from '@/features/workspaces/presets';
import { bridgeStorage } from './storage';

export interface ShellState {
  view: ShellView;
  /** The preset Home returns to. */
  lastPreset: PresetId;
  /** Per community, the text channel last opened: the presets open it again. */
  lastText: Record<Id, Id>;
  showPreset(id: PresetId): void;
  goHome(): void;
  leaveHome(): void;
  rememberText(communityId: Id, channelId: Id): void;
}

type Persisted = Pick<ShellState, 'view' | 'lastPreset' | 'lastText'>;

/** Stored state from an older or tampered store: unknown views and presets become Community. */
export function sanitizeShell(raw: unknown): Persisted {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>;
  const lastPreset = isPresetId(r.lastPreset) ? r.lastPreset : 'community';
  const view: ShellView = r.view === 'home' || isPresetId(r.view) ? r.view : 'community';
  const lastText = r.lastText && typeof r.lastText === 'object' ? Object.fromEntries(Object.entries(r.lastText).filter(([, v]) => typeof v === 'string')) as Record<Id, Id> : {};
  return { view, lastPreset, lastText };
}

export const useShell = create<ShellState>()(persist((set, get) => ({
  view: 'community',
  lastPreset: 'community',
  lastText: {},
  showPreset: (id) => set({ view: id, lastPreset: id }),
  goHome: () => set({ view: 'home' }),
  leaveHome: () => set({ view: get().lastPreset }),
  rememberText: (communityId, channelId) => set({ lastText: { ...get().lastText, [communityId]: channelId } }),
}), {
  name: 'muster.shell.v1',
  version: 1,
  storage: createJSONStorage(() => bridgeStorage),
  partialize: (s) => ({ view: s.view, lastPreset: s.lastPreset, lastText: s.lastText }),
  merge: (stored, current) => ({ ...current, ...sanitizeShell(stored) }),
}));
