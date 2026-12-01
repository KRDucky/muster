import type { DockviewApi } from 'dockview';
import type { Id } from '@/types/models';
import type { ModuleId, ModuleParams } from '@/types/workspace';
export declare const bindDockviewApi: (api: DockviewApi | null) => void;
export declare const getDockviewApi: () => DockviewApi | null;
export declare function openModule(module: ModuleId, params?: ModuleParams): import("dockview-core").IDockviewPanel | undefined;
/** Reuses an open tab for that channel, else retargets the active channel tab, else opens a new tab. */
export declare function openChannel(channelId: Id, opts?: {
    newTab?: boolean;
}): Promise<void>;
/** Keyboard alternative to drag-and-drop: move the active panel to a neighbouring group. */
export declare function moveActivePanel(direction: 'left' | 'right' | 'above' | 'below'): void;
