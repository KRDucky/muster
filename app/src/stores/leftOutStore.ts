import { create } from 'zustand';

/** Servers that did not answer the last time a cross-server list loaded, by list name. */
export interface LeftOutState {
  byList: Record<string, string[]>;
  set(list: string, origins: string[]): void;
}

export const useLeftOut = create<LeftOutState>()((set) => ({
  byList: {},
  set: (list, origins) => set((s) => ({ byList: { ...s.byList, [list]: origins } })),
}));
