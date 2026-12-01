import type { DockviewApi } from 'dockview';
import type { ModuleId, ModuleParams, WorkspacePreset } from '@/types/workspace';
export declare const newPanelId: (module: ModuleId) => string;
type Position = Parameters<DockviewApi['addPanel']>[0]['position'];
/** Adds a module panel, enforcing the registry's single-instance rule and minimum sizes. */
export declare function addModulePanel(api: DockviewApi, module: ModuleId, params?: ModuleParams, position?: Position): import("dockview-core").IDockviewPanel;
/**
 * Builds a preset: first the top group of every column (left→right) so columns are siblings
 * in the root split, then the stacked groups below each top group, then proportional sizes.
 */
export declare function applyPreset(api: DockviewApi, preset: WorkspacePreset): void;
export {};
