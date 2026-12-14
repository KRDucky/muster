import { useEffect, useState } from 'react';
import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { Id } from '@/types/models';
import type { ModuleId, ModuleParams, PresetId, ShellView } from '@/types/workspace';
import { isPresetId } from '@/features/workspaces/presets';
import { bridgeStorage } from './storage';
import { useUi } from './uiStore';

/** Something to open once the view it belongs in has been built. */
export interface PendingOpen { module: ModuleId; params: ModuleParams }

export interface ShellState {
  view: ShellView;
  /** The preset Home returns to. */
  lastPreset: PresetId;
  /** Per community, the text channel last opened: the presets open it again. */
  lastText: Record<Id, Id>;
  /** Per community, the game group the navigator shows. */
  lastGroup: Record<Id, Id>;
  /** The community last picked, restored after a reload (useUi holds the live value). */
  lastCommunity: Id | null;
  /** Opened in a view that had no card for it: applied after that view is built. Not saved. */
  pending: PendingOpen | null;
  /** Bumped to rebuild the current view (also an escape hatch: re-clicking the active tab). */
  nonce: number;
  showPreset(id: PresetId): void;
  goHome(): void;
  leaveHome(): void;
  rememberText(communityId: Id, channelId: Id): void;
  rememberGroup(communityId: Id, groupId: Id): void;
  /** Drops a community's remembered group (it no longer exists). */
  forgetGroup(communityId: Id): void;
  /** Switch to a view and open something in it once built. */
  openIn(view: ShellView, open: PendingOpen): void;
  rebuild(): void;
  /** The pending open, cleared. */
  takePending(): PendingOpen | null;
}

type Persisted = Pick<ShellState, 'view' | 'lastPreset' | 'lastText' | 'lastGroup' | 'lastCommunity'>;

/** A stored id-to-id map, keeping only string values (anything else is dropped). */
const idMap = (raw: unknown): Record<Id, Id> =>
  raw && typeof raw === 'object' ? Object.fromEntries(Object.entries(raw).filter(([, v]) => typeof v === 'string')) as Record<Id, Id> : {};

/** Stored state from an older or tampered store: unknown views and presets become Community. */
export function sanitizeShell(raw: unknown): Persisted {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>;
  const lastPreset = isPresetId(r.lastPreset) ? r.lastPreset : 'community';
  const view: ShellView = r.view === 'home' || isPresetId(r.view) ? r.view : 'community';
  const lastText = idMap(r.lastText);
  const lastGroup = idMap(r.lastGroup);
  const lastCommunity = typeof r.lastCommunity === 'string' && r.lastCommunity ? r.lastCommunity : null;
  return { view, lastPreset, lastText, lastGroup, lastCommunity };
}

export const useShell = create<ShellState>()(persist((set, get) => ({
  view: 'community',
  lastPreset: 'community',
  lastText: {},
  lastGroup: {},
  lastCommunity: null,
  pending: null,
  nonce: 0,
  showPreset: (id) => set({ view: id, lastPreset: id }),
  goHome: () => set({ view: 'home' }),
  leaveHome: () => set({ view: get().lastPreset }),
  rememberText: (communityId, channelId) => set({ lastText: { ...get().lastText, [communityId]: channelId } }),
  rememberGroup: (communityId, groupId) => set({ lastGroup: { ...get().lastGroup, [communityId]: groupId } }),
  forgetGroup: (communityId) => { const { [communityId]: _gone, ...rest } = get().lastGroup; set({ lastGroup: rest }); },
  openIn: (view, open) => set({ view, ...(view === 'home' ? {} : { lastPreset: view }), pending: open, nonce: get().nonce + 1 }),
  rebuild: () => set({ nonce: get().nonce + 1 }),
  takePending: () => { const p = get().pending; if (p) set({ pending: null }); return p; },
}), {
  name: 'muster.shell.v1',
  version: 1,
  storage: createJSONStorage(() => bridgeStorage),
  partialize: (s) => ({ view: s.view, lastPreset: s.lastPreset, lastText: s.lastText, lastGroup: s.lastGroup, lastCommunity: s.lastCommunity }),
  merge: (stored, current) => ({ ...current, ...sanitizeShell(stored) }),
  // The saved community becomes the active one; useActiveCommunityFallback corrects it if it is gone.
  onRehydrateStorage: () => (state) => { if (state?.lastCommunity) useUi.getState().set({ activeCommunityId: state.lastCommunity }); },
}));

// Every community picked is remembered for the next start (none, once none is active).
useUi.subscribe((s, prev) => { if (s.activeCommunityId !== prev.activeCommunityId) useShell.setState({ lastCommunity: s.activeCommunityId || null }); });

/**
 * True once the saved shell (view, last channels) has loaded. The workspace waits for it, so a
 * reload doesn't build the default view first and then rebuild the saved one. Stays true after.
 */
export function useShellHydrated(): boolean {
  const [done, setDone] = useState(() => useShell.persist.hasHydrated());
  useEffect(() => {
    if (done) return undefined;
    const off = useShell.persist.onFinishHydration(() => setDone(true));
    if (useShell.persist.hasHydrated()) setDone(true);
    return off;
  }, [done]);
  return done;
}
