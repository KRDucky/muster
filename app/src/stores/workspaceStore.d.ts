import type { Id } from '@/types/models';
import type { WorkspaceDocument } from '@/types/workspace';
export interface WorkspaceState {
    workspaces: WorkspaceDocument[];
    activeId: string;
    editing: boolean;
    /** Bumped to make WorkspaceHost rebuild from preset (reset). */
    resetNonce: number;
    activate(id: string): void;
    setEditing(on: boolean): void;
    saveLayout(id: string, layout: unknown): void;
    create(name: string, fromId: string, layout: unknown): string;
    duplicate(id: string): string;
    rename(id: string, name: string): void;
    remove(id: string): void;
    setLocked(id: string, locked: boolean): void;
    assign(id: string, assignment: WorkspaceDocument['assignment']): void;
    reset(id: string): void;
    importJson(text: string): string;
    exportJson(id: string): string;
    workspaceForCommunity(communityId: Id): WorkspaceDocument | undefined;
}
export declare const useWorkspaces: import("zustand").UseBoundStore<Omit<import("zustand").StoreApi<WorkspaceState>, "persist" | "setState"> & {
    setState(partial: Partial<WorkspaceState> | WorkspaceState | ((state: WorkspaceState) => Partial<WorkspaceState> | WorkspaceState), replace?: false | undefined): unknown;
    setState(state: WorkspaceState | ((state: WorkspaceState) => WorkspaceState), replace: true): unknown;
    persist: {
        setOptions: (options: Partial<import("zustand/middleware").PersistOptions<WorkspaceState, unknown, unknown>>) => void;
        clearStorage: () => void;
        rehydrate: () => Promise<void>;
        hasHydrated: () => boolean;
        onHydrate: (fn: (state: WorkspaceState) => void) => () => void;
        onFinishHydration: (fn: (state: WorkspaceState) => void) => () => void;
        getOptions: () => Partial<import("zustand/middleware").PersistOptions<WorkspaceState, unknown, unknown>>;
    };
}>;
