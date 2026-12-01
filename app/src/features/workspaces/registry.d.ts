import type { FunctionComponent } from 'react';
import type { IDockviewPanelProps } from 'dockview';
import type { ModuleDefinition, ModuleId, ModuleParams } from '@/types/workspace';
type PanelComponent = FunctionComponent<IDockviewPanelProps<ModuleParams>>;
/**
 * Central module registry. Adding a panel type = add one entry here.
 * Presets, the module library, the palette and Dockview all read from this list.
 */
export declare const MODULES: ModuleDefinition[];
export declare function getModule(id: ModuleId | string): ModuleDefinition;
/** Component map handed to Dockview. */
export declare const dockviewComponents: Record<ModuleId, PanelComponent>;
export {};
