import type { WorkspacePreset } from '@/types/workspace';
/**
 * Default workspaces. Pure data: each preset is columns → stacked groups → tabbed panels,
 * all referencing modules from the registry. No preset has its own components.
 */
export declare const PRESETS: WorkspacePreset[];
export declare const getPreset: (id: string | null | undefined) => WorkspacePreset;
