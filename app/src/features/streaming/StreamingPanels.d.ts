import type { IDockviewPanelProps } from 'dockview';
import type { LiveStream } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
/** Unified player: the provider only changes the embed source and the privacy notice. */
export declare function StreamPlayer({ stream }: {
    stream: LiveStream;
}): import("react").JSX.Element;
export declare function StreamPlayerPanel({ params, api }: IDockviewPanelProps<ModuleParams>): import("react").JSX.Element;
export declare function StreamBrowserPanel(): import("react").JSX.Element;
export declare function StreamChatPanel(): import("react").JSX.Element;
export declare function ViewersPanel(): import("react").JSX.Element;
/** OBS-friendly broadcast setup for all three methods. */
export declare function BroadcastPanel(): import("react").JSX.Element;
