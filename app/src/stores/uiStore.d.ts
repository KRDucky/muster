import type { Id } from '@/types/models';
/** Transient, non-persisted UI state shared across the shell. */
export interface UiState {
    activeCommunityId: Id;
    overviewScope: Id | 'all';
    selectedEventId: Id;
    selectedDocumentId: Id;
    paletteOpen: boolean;
    libraryOpen: boolean;
    preferencesOpen: boolean;
    toasts: {
        id: number;
        text: string;
    }[];
    set: (patch: Partial<Omit<UiState, 'set' | 'toast'>>) => void;
    toast: (text: string) => void;
}
export declare const useUi: import("zustand").UseBoundStore<import("zustand").StoreApi<UiState>>;
