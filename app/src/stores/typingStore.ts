import { create } from 'zustand';
import type { Id } from '@/types/models';

/** How long an indicator stays after the last `typing.started` (API.md "Typing"). */
export const TYPING_SHOWN_MS = 10_000;

interface TypingState {
  /** channel → member → when their last `typing.started` arrived. */
  byChannel: Record<Id, Record<Id, number>>;
  started(channelId: Id, userId: Id, now?: number): void;
  stopped(channelId: Id, userId: Id): void;
  /** Members typing in the channel now, in the order they started. */
  typingIn(channelId: Id, now?: number): Id[];
  /** Drops expired indicators, and channels left with none. */
  prune(now?: number): void;
}

export const useTyping = create<TypingState>((set, get) => ({
  byChannel: {},
  started: (channelId, userId, now = Date.now()) => set((s) => ({ byChannel: { ...s.byChannel, [channelId]: { ...s.byChannel[channelId], [userId]: now } } })),
  stopped: (channelId, userId) => set((s) => {
    if (!s.byChannel[channelId]?.[userId]) return s;
    const { [userId]: _gone, ...rest } = s.byChannel[channelId];
    return { byChannel: { ...s.byChannel, [channelId]: rest } };
  }),
  prune: (now = Date.now()) => set((s) => {
    const byChannel: TypingState['byChannel'] = {};
    let changed = false;
    for (const [channelId, members] of Object.entries(s.byChannel)) {
      const live = Object.fromEntries(Object.entries(members).filter(([, at]) => now - at < TYPING_SHOWN_MS));
      if (!Object.keys(live).length || Object.keys(live).length !== Object.keys(members).length) changed = true;
      if (Object.keys(live).length) byChannel[channelId] = live;
    }
    return changed ? { byChannel } : s;
  }),
  typingIn: (channelId, now = Date.now()) => Object.entries(get().byChannel[channelId] ?? {}).filter(([, at]) => now - at < TYPING_SHOWN_MS).map(([id]) => id),
}));
