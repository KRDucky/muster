import type { ComponentType, FunctionComponent } from 'react';
import type { IDockviewPanelProps } from 'dockview';
import {
  AudioLines, Bell, BookOpen, Calendar, CalendarCheck, CalendarClock, Cast, CheckSquare, Compass, Crosshair, Flag, FolderTree,
  GitCommitVertical, Hash, Headphones, Inbox, Link2, ListTree, Mail, Megaphone, MessageCircle, MessageSquare, Network, Radio,
  Shield, Tv, UserRound, Users, Video, Eye, Zap, PlaySquare,
} from 'lucide-react';
import type { ModuleDefinition, ModuleId, ModuleParams } from '@/types/workspace';
import { PanelErrorBoundary } from '@/components/ui/QueryState';
import { ChannelPanel } from '@/features/channels/ChannelPanel';
import { CommunitiesPanel, NavigatorPanel } from '@/features/communities/CommunityPanels';
import { DirectMessagesPanel } from '@/features/messaging/DirectMessagesPanel';
import { CallPanel, VoiceRoomPanel } from '@/features/voice/VoicePanels';
import { BroadcastPanel, StreamBrowserPanel, StreamChatPanel, StreamPlayerPanel, ViewersPanel } from '@/features/streaming/StreamingPanels';
import { AvailabilityPanel, CalendarPanel, EventDetailsPanel } from '@/features/calendar/CalendarPanels';
import { DocumentCommentsPanel, DocumentEditorPanel, DocumentOutlinePanel, DocumentRelatedPanel, DocumentRevisionsPanel, DocumentTreePanel } from '@/features/documents/DocumentPanels';
import { ActiveVoicePanel, ActivityPanel, AnnouncementsWidget, FriendsPanel, InvitationsPanel, LiveNowPanel, MembersPanel, MyTasksPanel, NotificationsPanel, UnreadPanel, UpcomingEventsPanel } from '@/features/overview/OverviewPanels';
import { ObjectivesPanel, OperationPanel } from '@/features/operations/OperationPanels';
import { DiscoverPanel } from '@/features/federation/DiscoverPanel';
import { AdministrationPanel } from '@/features/administration/AdministrationPanel';

type PanelComponent = FunctionComponent<IDockviewPanelProps<ModuleParams>>;
/** Every panel gets an error boundary, so one failing module never takes down the workspace. */
const guard = (C: ComponentType<IDockviewPanelProps<ModuleParams>> | ComponentType): PanelComponent => {
  const Guarded = (p: IDockviewPanelProps<ModuleParams>) => <PanelErrorBoundary><C {...p} /></PanelErrorBoundary>;
  Guarded.displayName = `Guarded(${C.displayName ?? C.name})`;
  return Guarded;
};

const def = (d: Omit<ModuleDefinition, 'component'> & { component: ComponentType<IDockviewPanelProps<ModuleParams>> | ComponentType }): ModuleDefinition => ({ ...d, component: guard(d.component) });

/**
 * Central module registry. Adding a panel type = add one entry here.
 * Presets, the module library, the palette and Dockview all read from this list.
 */
export const MODULES: ModuleDefinition[] = [
  def({ id: 'navigator', title: 'Navigator', description: 'Groups, categories and channels for a community.', icon: ListTree, category: 'Navigation', component: NavigatorPanel, multiInstance: false, minWidth: 220, minHeight: 200 }),
  def({ id: 'channel', title: 'Channel', description: 'Any channel type. Open as many as you like.', icon: Hash, category: 'Communication', component: ChannelPanel, multiInstance: true, minWidth: 320, minHeight: 220, getTitle: (p) => p.channelId ?? 'Channel' }),
  def({ id: 'direct-messages', title: 'Direct messages', description: 'Private and group conversations.', icon: MessageCircle, category: 'Communication', component: DirectMessagesPanel, multiInstance: true, minWidth: 340, minHeight: 240 }),
  def({ id: 'voice-room', title: 'Voice room', description: 'One room with participants, volume and whisper.', icon: Headphones, category: 'Voice & video', component: VoiceRoomPanel, multiInstance: true, minWidth: 240, minHeight: 160, getTitle: (p) => p.roomId ?? 'Room' }),
  def({ id: 'call', title: 'Video call', description: 'Webcams and screen shares (Jitsi).', icon: Video, category: 'Voice & video', component: CallPanel, multiInstance: false, minWidth: 360, minHeight: 240 }),
  def({ id: 'members', title: 'Members', description: 'Who is online, with squad status.', icon: Users, category: 'People', component: MembersPanel, multiInstance: false, minWidth: 220, minHeight: 160 }),
  def({ id: 'friends', title: 'Friends', description: 'Friends across every instance.', icon: UserRound, category: 'People', component: FriendsPanel, multiInstance: false, minWidth: 240, minHeight: 160 }),
  def({ id: 'communities', title: 'Communities', description: 'Your communities, grouped by instance.', icon: Network, category: 'Overview', component: CommunitiesPanel, multiInstance: false, minWidth: 240, minHeight: 160 }),
  def({ id: 'activity', title: 'Activity', description: 'Recent happenings across communities.', icon: Zap, category: 'Overview', component: ActivityPanel, multiInstance: false, minWidth: 260, minHeight: 160 }),
  def({ id: 'unread', title: 'Unread', description: 'Conversations with unread messages.', icon: Inbox, category: 'Overview', component: UnreadPanel, multiInstance: false, minWidth: 240, minHeight: 160 }),
  def({ id: 'upcoming-events', title: 'Upcoming events', description: 'Next events and your RSVP.', icon: CalendarClock, category: 'Overview', component: UpcomingEventsPanel, multiInstance: false, minWidth: 260, minHeight: 160 }),
  def({ id: 'active-voice', title: 'Active voice rooms', description: 'Rooms with people in them now.', icon: AudioLines, category: 'Overview', component: ActiveVoicePanel, multiInstance: false, minWidth: 260, minHeight: 140 }),
  def({ id: 'live-now', title: 'Live now', description: 'Broadcasts from your communities.', icon: Radio, category: 'Overview', component: LiveNowPanel, multiInstance: false, minWidth: 260, minHeight: 140 }),
  def({ id: 'invitations', title: 'Invitations', description: 'Community, event and friend invites.', icon: Mail, category: 'Overview', component: InvitationsPanel, multiInstance: false, minWidth: 240, minHeight: 140 }),
  def({ id: 'announcements', title: 'Announcements', description: 'Important announcements.', icon: Megaphone, category: 'Overview', component: AnnouncementsWidget, multiInstance: false, minWidth: 300, minHeight: 140 }),
  def({ id: 'my-tasks', title: 'My tasks', description: 'Tasks assigned to you.', icon: CheckSquare, category: 'Overview', component: MyTasksPanel, multiInstance: false, minWidth: 240, minHeight: 140 }),
  def({ id: 'notifications', title: 'Notifications', description: 'Notification center as a panel.', icon: Bell, category: 'Overview', component: () => <NotificationsPanel />, multiInstance: false, minWidth: 300, minHeight: 200 }),
  def({ id: 'stream-player', title: 'Stream player', description: 'Unified player for any provider.', icon: Tv, category: 'Streaming', component: StreamPlayerPanel, multiInstance: true, minWidth: 440, minHeight: 260 }),
  def({ id: 'stream-chat', title: 'Stream chat', description: 'Chat for the current stream.', icon: MessageSquare, category: 'Streaming', component: StreamChatPanel, multiInstance: false, minWidth: 260, minHeight: 200 }),
  def({ id: 'stream-browser', title: 'Stream browser', description: 'Find live broadcasts.', icon: PlaySquare, category: 'Streaming', component: StreamBrowserPanel, multiInstance: false, minWidth: 280, minHeight: 160 }),
  def({ id: 'viewers', title: 'Viewers', description: 'Who is watching.', icon: Eye, category: 'Streaming', component: ViewersPanel, multiInstance: false, minWidth: 220, minHeight: 140 }),
  def({ id: 'broadcast', title: 'Broadcast', description: 'Go live: provider, OBS settings, status.', icon: Cast, category: 'Streaming', component: BroadcastPanel, multiInstance: false, minWidth: 320, minHeight: 240 }),
  def({ id: 'calendar', title: 'Calendar', description: 'Month, week, day and agenda.', icon: Calendar, category: 'Planning', component: CalendarPanel, multiInstance: true, minWidth: 440, minHeight: 300, defaultParams: { calendarView: 'month' } }),
  def({ id: 'availability', title: 'Availability', description: 'Member availability and suggested times.', icon: CalendarCheck, category: 'Planning', component: AvailabilityPanel, multiInstance: false, minWidth: 380, minHeight: 260 }),
  def({ id: 'event-details', title: 'Event details', description: 'RSVP, attendees, time zones.', icon: Calendar, category: 'Planning', component: EventDetailsPanel, multiInstance: false, minWidth: 280, minHeight: 240 }),
  def({ id: 'operation', title: 'Operation', description: 'Phase, squads and readiness.', icon: Crosshair, category: 'Operations', component: OperationPanel, multiInstance: false, minWidth: 260, minHeight: 200 }),
  def({ id: 'objectives', title: 'Objectives', description: 'Mission objectives by squad.', icon: Flag, category: 'Operations', component: ObjectivesPanel, multiInstance: false, minWidth: 260, minHeight: 160 }),
  def({ id: 'document-tree', title: 'Documents', description: 'Hierarchical knowledge base.', icon: FolderTree, category: 'Documents', component: DocumentTreePanel, multiInstance: false, minWidth: 220, minHeight: 200 }),
  def({ id: 'document-editor', title: 'Editor', description: 'Rich text, Markdown and BBCode.', icon: BookOpen, category: 'Documents', component: DocumentEditorPanel, multiInstance: true, minWidth: 440, minHeight: 300 }),
  def({ id: 'document-outline', title: 'Contents', description: 'Table of contents.', icon: ListTree, category: 'Documents', component: DocumentOutlinePanel, multiInstance: false, minWidth: 200, minHeight: 120 }),
  def({ id: 'document-revisions', title: 'Revisions', description: 'Revision history with restore.', icon: GitCommitVertical, category: 'Documents', component: DocumentRevisionsPanel, multiInstance: false, minWidth: 240, minHeight: 140 }),
  def({ id: 'document-comments', title: 'Comments', description: 'Discussion on the open document.', icon: MessageSquare, category: 'Documents', component: DocumentCommentsPanel, multiInstance: false, minWidth: 240, minHeight: 160 }),
  def({ id: 'document-related', title: 'Related', description: 'Links and backlinks.', icon: Link2, category: 'Documents', component: DocumentRelatedPanel, multiInstance: false, minWidth: 200, minHeight: 120 }),
  def({ id: 'administration', title: 'Administration', description: 'Members, roles, channels, moderation.', icon: Shield, category: 'Management', component: AdministrationPanel, multiInstance: false, minWidth: 600, minHeight: 360 }),
  def({ id: 'discover', title: 'Discover', description: 'Federated community directory.', icon: Compass, category: 'Management', component: DiscoverPanel, multiInstance: false, minWidth: 560, minHeight: 360 }),
];

const byId = new Map(MODULES.map((m) => [m.id, m]));
export function getModule(id: ModuleId | string): ModuleDefinition {
  const m = byId.get(id as ModuleId);
  if (!m) throw new Error(`Unknown module "${id}"`);
  return m;
}
/** Component map handed to Dockview. */
export const dockviewComponents = Object.fromEntries(MODULES.map((m) => [m.id, m.component])) as Record<ModuleId, PanelComponent>;
