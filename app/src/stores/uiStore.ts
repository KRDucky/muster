import { create } from 'zustand';
import type { Id } from '@/types/models';

/** Transient, non-persisted UI state shared across the shell. */
export interface UiState {
  activeCommunityId: Id;
  overviewScope: Id | 'all';
  /** The occurrence the event details panel shows. */
  selectedOccurrence: { eventId: Id; occurrence: string } | null;
  /** The document the documents panels show, with its channel (null when not known, e.g. from a notification). */
  selectedDocument: { id: Id; channelId: Id | null } | null;
  paletteOpen: boolean;
  libraryOpen: boolean;
  preferencesOpen: boolean;
  toasts: { id: number; text: string }[];
  set: (patch: Partial<Omit<UiState, 'set' | 'toast'>>) => void;
  toast: (text: string) => void;
}

let toastId = 0;
export const useUi = create<UiState>()((set, get) => ({
  activeCommunityId: 'vgc',
  overviewScope: 'all',
  selectedOccurrence: null,
  selectedDocument: null,
  paletteOpen: false,
  libraryOpen: false,
  preferencesOpen: false,
  toasts: [],
  set: (patch) => set(patch),
  toast(text) {
    const id = ++toastId;
    set({ toasts: [...get().toasts, { id, text }] });
    setTimeout(() => set({ toasts: get().toasts.filter((t) => t.id !== id) }), 3500);
  },
}));
