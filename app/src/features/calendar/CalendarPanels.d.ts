import type { IDockviewPanelProps } from 'dockview';
import type { ModuleParams } from '@/types/workspace';
/** Month / week / day / agenda over the aggregated personal + community calendars. */
export declare function CalendarPanel({ params, api }: IDockviewPanelProps<ModuleParams>): import("react").JSX.Element;
export declare function EventDetailsPanel(): import("react").JSX.Element;
/** Scheduling: member availability heatmap with suggested slots that create calendar events. */
export declare function AvailabilityPanel(): import("react").JSX.Element;
