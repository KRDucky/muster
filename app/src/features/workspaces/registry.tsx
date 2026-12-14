import type { ComponentType, FunctionComponent } from 'react';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleId, ModuleParams } from '@/types/workspace';
import { PANEL_MODULE } from '@/types/capabilities';
import { PanelErrorBoundary, StateMessage } from '@/components/ui/QueryState';
import { liveMode, MOCK_ONLY } from './presets';
import { ServerGate } from '@/components/ui/ServerGates';
import { useCommunities } from '@/hooks/queries';
import { originOf } from '@/services/http/scopedId';
import { useUi } from '@/stores/uiStore';
import { ChannelPanel } from '@/features/channels/ChannelPanel';
import { NavigatorPanel } from '@/features/communities/CommunityPanels';
import { DirectMessagesPanel } from '@/features/messaging/DirectMessagesPanel';
import { CallPanel, VoiceRoomPanel } from '@/features/voice/VoicePanels';
import { TransmitTargetsPanel } from '@/features/voice/TransmitTargetsPanel';
import { BroadcastPanel, StreamChatPanel, StreamPlayerPanel, ViewersPanel } from '@/features/streaming/StreamingPanels';
import { AvailabilityPanel, CalendarPanel, EventDetailsPanel } from '@/features/calendar/CalendarPanels';
import { DocumentEditorPanel } from '@/features/documents/DocumentPanels';
import { ActiveVoicePanel, FriendsPanel, LiveNowPanel, MembersPanel, MyTasksPanel } from '@/features/overview/OverviewPanels';
import { ObjectivesPanel, OperationPanel } from '@/features/operations/OperationPanels';
import { DiscoverPanel } from '@/features/discovery/DiscoverPanel';
import { CapabilitiesPanel, ConnectionsPanel, SteamFriendsPanel } from '@/features/servers/ServerPanels';
import { HomeOverviewPanel } from '@/features/overview/HomeOverview';
import { AdministrationPanel } from '@/features/administration/AdministrationPanel';
import { ForumBoardPanel } from '@/features/forums/ForumBoard';

type PanelProps = IDockviewPanelProps<ModuleParams>;
type PanelComponent = FunctionComponent<PanelProps>;

/**
 * Panel components by module id. Metadata lives in ./modules.ts; this file is the only place
 * that imports panel components, and only WorkspaceHost imports this file. The Record type
 * makes a missing component a compile error.
 */
const PANELS: Record<ModuleId, ComponentType<PanelProps> | ComponentType> = {
  navigator: NavigatorPanel, channel: ChannelPanel, 'direct-messages': DirectMessagesPanel,
  'voice-room': VoiceRoomPanel, 'transmit-targets': TransmitTargetsPanel, call: CallPanel,
  members: MembersPanel, friends: FriendsPanel, 'steam-friends': SteamFriendsPanel,
  'home-overview': HomeOverviewPanel, 'active-voice': ActiveVoicePanel,
  'live-now': LiveNowPanel, 'my-tasks': MyTasksPanel,
  'stream-player': StreamPlayerPanel, 'stream-chat': StreamChatPanel, viewers: ViewersPanel, broadcast: BroadcastPanel,
  calendar: CalendarPanel, availability: AvailabilityPanel, 'event-details': EventDetailsPanel,
  operation: OperationPanel, objectives: ObjectivesPanel,
  'forum-board': ForumBoardPanel,
  'document-editor': DocumentEditorPanel,
  administration: AdministrationPanel, discover: DiscoverPanel, connections: ConnectionsPanel, capabilities: CapabilitiesPanel,
};

/** Capability-dependent panels check the active community's server. */
function useActiveServerId() {
  const active = useUi((s) => s.activeCommunityId);
  const listed = useCommunities().data?.find((c) => c.id === active)?.instanceId;
  // The tagged id still names its server after sign-out drops it from the list.
  return originOf(active) ?? listed;
}

/** Every panel gets an error boundary (one failing module never takes down the workspace) and, when needed, a capability gate. */
const guard = (id: ModuleId, C: ComponentType<PanelProps> | ComponentType): PanelComponent => {
  const module = PANEL_MODULE[id];
  const Guarded = (p: PanelProps) => {
    const serverId = useActiveServerId();
    // Sample-data modules are never shown as real on a live server.
    const body = MOCK_ONLY.has(id) && liveMode()
      ? <StateMessage title="Not available on this server yet" body="Muster servers don't provide this yet." />
      : <C {...p} />;
    return <PanelErrorBoundary>{module ? <ServerGate serverId={serverId} module={module}>{body}</ServerGate> : body}</PanelErrorBoundary>;
  };
  Guarded.displayName = `Guarded(${C.displayName ?? C.name})`;
  return Guarded;
};

/** Component map handed to Dockview. */
export const dockviewComponents = Object.fromEntries(Object.entries(PANELS).map(([id, C]) => [id, guard(id as ModuleId, C)])) as Record<ModuleId, PanelComponent>;
