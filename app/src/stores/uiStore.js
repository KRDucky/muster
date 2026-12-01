import { create } from 'zustand';
let toastId = 0;
export const useUi = create()((set, get) => ({
    activeCommunityId: 'vgc',
    overviewScope: 'all',
    selectedEventId: 'e1',
    selectedDocumentId: 'comms',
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
