import type { IDockviewPanelProps } from 'dockview';
import type { ModuleParams } from '@/types/workspace';
/** Communities grouped by the instance that hosts them. */
export declare function CommunitiesPanel(): import("react").JSX.Element;
/** Groups → categories → channels for one community. Collapsible; not a permanent sidebar. */
export declare function NavigatorPanel(_props: IDockviewPanelProps<ModuleParams>): import("react").JSX.Element;
