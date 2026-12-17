import { create } from 'zustand';
import type { Id } from '@/types/models';

/** Transient, non-persisted UI state shared across the shell. */
export interface UiState {
  activeCommunityId: Id;
  /** The occurrence the event details panel shows. */
  selectedOccurrence: { eventId: Id; occurrence: string } | null;
  /** The document the documents panels show, with its channel (null when not known, e.g. from a notification). */
  selectedDocument: { id: Id; channelId: Id | null } | null;
  /** A forum post to show (from a link or a notification): its forum's topic list opens the topic there, then clears it. */
  /** A post to show in its forum's topic list; `at` (ms) lets a focus nobody took in time be dropped. */
  forumFocus: { channelId: Id; threadId: Id; page: number; postNumber: number; at: number } | null;
  paletteOpen: boolean;
  preferencesOpen: boolean;
  toasts: { id: number; text: string }[];
  set: (patch: Partial<Omit<UiState, 'set' | 'toast'>>) => void;
  toast: (text: string) => void;
}

let toastId = 0;
export const useUi = create<UiState>()((set, get) => ({
  activeCommunityId: 'vgc',
  selectedOccurrence: null,
  selectedDocument: null,
  forumFocus: null,
  paletteOpen: false,
  preferencesOpen: false,
  toasts: [],
  set: (patch) => set(patch),
  toast(text) {
    const id = ++toastId;
    set({ toasts: [...get().toasts, { id, text }] });
    setTimeout(() => set({ toasts: get().toasts.filter((t) => t.id !== id) }), 3500);
  },
}));
