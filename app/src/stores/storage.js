import { desktop } from '@/services/container';
/** zustand persist storage backed by the DesktopBridge (Tauri store in production). */
export const bridgeStorage = {
    getItem: async (name) => { const v = await desktop().storage.get(name); return v ?? null; },
    setItem: async (name, value) => { await desktop().storage.set(name, value); },
    removeItem: async (name) => { await desktop().storage.remove(name); },
};
