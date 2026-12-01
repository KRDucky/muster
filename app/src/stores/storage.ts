import type { StateStorage } from 'zustand/middleware';
import { desktop } from '@/services/container';

/** zustand persist storage backed by the DesktopBridge (Tauri store in production). */
export const bridgeStorage: StateStorage = {
  getItem: async (name) => { const v = await desktop().storage.get<string>(name); return v ?? null; },
  setItem: async (name, value) => { await desktop().storage.set(name, value); },
  removeItem: async (name) => { await desktop().storage.remove(name); },
};
