import type { IDockviewPanelProps } from 'dockview';
import type { Channel } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
export declare function VoiceChannelView({ channel }: {
    channel: Channel;
}): import("react").JSX.Element;
export declare function VoiceRoomPanel({ params }: IDockviewPanelProps<ModuleParams>): import("react").JSX.Element;
/** Jitsi call surface. Reads the session; never owns it. */
export declare function CallPanel(props: IDockviewPanelProps<ModuleParams>): import("react").JSX.Element;
