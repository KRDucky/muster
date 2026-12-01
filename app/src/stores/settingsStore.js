import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import { bridgeStorage } from './storage';
export const useSettings = create()(persist((set) => ({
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
export function resolveScale(scale, width) {
    if (scale !== 'auto')
        return scale;
    if (width >= 3400)
        return 1.5;
    if (width >= 2400)
        return 1.25;
    return 1;
}
