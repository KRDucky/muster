import {
  AudioLines, Bell, BookOpen, Calendar, CalendarCheck, CalendarClock, Cast, CheckSquare, Compass, Crosshair, Flag, FolderTree,
  GitCommitVertical, Hash, Headphones, Inbox, Link2, ListTree, Mail, Megaphone, MessageCircle, MessageSquare, MessagesSquare, Network, Radio,
  RadioTower, Server, Shield, SlidersHorizontal, Tv, UserRound, Users, Video, Eye, Zap, PlaySquare, Gamepad2,
} from 'lucide-react';
import type { ModuleDefinition, ModuleId } from '@/types/workspace';

/**
 * Module metadata: one entry per dockable panel type. No React components here, so layout code,
 * presets, the library and the palette can import it without pulling in every panel (and without
 * import cycles back through features/workspaces/actions). Components live in registry.tsx.
 * Server capability requirements live in types/capabilities.ts (PANEL_MODULE).
 */
export const MODULES: ModuleDefinition[] = [
  { id: 'navigator', title: 'Navigator', description: 'Groups, categories and channels for a community.', icon: ListTree, category: 'Navigation', multiInstance: false, minWidth: 220, minHeight: 200 },
  { id: 'channel', title: 'Channel', description: 'Any channel type. Open as many as you like.', icon: Hash, category: 'Communication', multiInstance: true, minWidth: 320, minHeight: 220, getTitle: (p) => p.channelId ?? 'Channel' },
  { id: 'forum-board', title: 'Forums', description: 'Forum board: sections, sub-forums and their latest threads.', icon: MessagesSquare, category: 'Communication', multiInstance: false, minWidth: 320, minHeight: 220 },
  { id: 'direct-messages', title: 'Direct messages', description: 'Private and group conversations.', icon: MessageCircle, category: 'Communication', multiInstance: true, minWidth: 340, minHeight: 240 },
  { id: 'voice-room', title: 'Voice room', description: 'One room with participants, volume and whisper.', icon: Headphones, category: 'Voice & video', multiInstance: true, minWidth: 240, minHeight: 160, getTitle: (p) => p.roomId ?? 'Room' },
  { id: 'transmit-targets', title: 'Transmit targets', description: 'Hold-to-talk targets: rooms, people, roles, broadcast.', icon: RadioTower, category: 'Voice & video', multiInstance: false, minWidth: 260, minHeight: 200 },
  { id: 'call', title: 'Video call', description: 'Webcams and screen shares. P2P for private calls.', icon: Video, category: 'Voice & video', multiInstance: false, minWidth: 360, minHeight: 240 },
  { id: 'members', title: 'Members', description: 'Who is online, with squad status.', icon: Users, category: 'People', multiInstance: false, minWidth: 220, minHeight: 160 },
  { id: 'friends', title: 'Friends', description: 'Friends on your connected servers.', icon: UserRound, category: 'People', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'steam-friends', title: 'Steam friends', description: 'Optional. Steam presence, kept separate from Muster.', icon: Gamepad2, category: 'People', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'communities', title: 'Communities', description: 'Your communities, grouped by server.', icon: Network, category: 'Overview', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'activity', title: 'Activity', description: 'Recent happenings across communities.', icon: Zap, category: 'Overview', multiInstance: false, minWidth: 260, minHeight: 160 },
  { id: 'unread', title: 'Unread', description: 'Conversations with unread messages.', icon: Inbox, category: 'Overview', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'home-overview', title: 'Overview', description: 'Unread, upcoming events, invitations and your tasks.', icon: CalendarClock, category: 'Overview', multiInstance: false, minWidth: 260, minHeight: 160 },
  { id: 'upcoming-events', title: 'Upcoming events', description: 'Next events and your RSVP.', icon: CalendarClock, category: 'Overview', multiInstance: false, minWidth: 260, minHeight: 160 },
  { id: 'active-voice', title: 'Active voice rooms', description: 'Rooms with people in them now.', icon: AudioLines, category: 'Overview', multiInstance: false, minWidth: 260, minHeight: 140 },
  { id: 'live-now', title: 'Live now', description: 'Broadcasts from your communities.', icon: Radio, category: 'Overview', multiInstance: false, minWidth: 260, minHeight: 140 },
  { id: 'invitations', title: 'Invitations', description: 'Community, event and friend invites.', icon: Mail, category: 'Overview', multiInstance: false, minWidth: 240, minHeight: 140 },
  { id: 'announcements', title: 'Announcements', description: 'Important announcements.', icon: Megaphone, category: 'Overview', multiInstance: false, minWidth: 300, minHeight: 140 },
  { id: 'my-tasks', title: 'My tasks', description: 'Tasks assigned to you.', icon: CheckSquare, category: 'Overview', multiInstance: false, minWidth: 240, minHeight: 140 },
  { id: 'notifications', title: 'Notifications', description: 'Notification center as a panel.', icon: Bell, category: 'Overview', multiInstance: false, minWidth: 300, minHeight: 200 },
  { id: 'stream-player', title: 'Stream player', description: 'Unified player for any provider.', icon: Tv, category: 'Streaming', multiInstance: true, minWidth: 440, minHeight: 260 },
  { id: 'stream-chat', title: 'Stream chat', description: 'Chat for the current stream.', icon: MessageSquare, category: 'Streaming', multiInstance: false, minWidth: 260, minHeight: 200 },
  { id: 'stream-browser', title: 'Stream browser', description: 'Find live broadcasts.', icon: PlaySquare, category: 'Streaming', multiInstance: false, minWidth: 280, minHeight: 160 },
  { id: 'viewers', title: 'Viewers', description: 'Who is watching.', icon: Eye, category: 'Streaming', multiInstance: false, minWidth: 220, minHeight: 140 },
  { id: 'broadcast', title: 'Broadcast', description: 'Go live: provider, OBS settings, status.', icon: Cast, category: 'Streaming', multiInstance: false, minWidth: 320, minHeight: 240 },
  { id: 'calendar', title: 'Calendar', description: 'Month, week, day and agenda.', icon: Calendar, category: 'Planning', multiInstance: true, minWidth: 440, minHeight: 300, defaultParams: { calendarView: 'month' } },
  { id: 'availability', title: 'Availability', description: 'Member availability and suggested times.', icon: CalendarCheck, category: 'Planning', multiInstance: false, minWidth: 380, minHeight: 260 },
  { id: 'event-details', title: 'Event details', description: 'RSVP, attendees, time zones.', icon: Calendar, category: 'Planning', multiInstance: false, minWidth: 280, minHeight: 240 },
  { id: 'operation', title: 'Operation', description: 'Phase, squads and readiness.', icon: Crosshair, category: 'Operations', multiInstance: false, minWidth: 260, minHeight: 200 },
  { id: 'objectives', title: 'Objectives', description: 'Mission objectives by squad.', icon: Flag, category: 'Operations', multiInstance: false, minWidth: 260, minHeight: 160 },
  { id: 'document-tree', title: 'Documents', description: 'Hierarchical knowledge base.', icon: FolderTree, category: 'Documents', multiInstance: false, minWidth: 220, minHeight: 200 },
  { id: 'document-editor', title: 'Editor', description: 'Rich text, Markdown and BBCode.', icon: BookOpen, category: 'Documents', multiInstance: true, minWidth: 440, minHeight: 300 },
  { id: 'document-outline', title: 'Contents', description: 'Table of contents.', icon: ListTree, category: 'Documents', multiInstance: false, minWidth: 200, minHeight: 120 },
  { id: 'document-revisions', title: 'Revisions', description: 'Revision history with restore.', icon: GitCommitVertical, category: 'Documents', multiInstance: false, minWidth: 240, minHeight: 140 },
  { id: 'document-comments', title: 'Comments', description: 'Discussion on the open document.', icon: MessageSquare, category: 'Documents', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'document-related', title: 'Related', description: 'Links and backlinks.', icon: Link2, category: 'Documents', multiInstance: false, minWidth: 200, minHeight: 120 },
  { id: 'administration', title: 'Administration', description: 'Members, roles, channels, moderation.', icon: Shield, category: 'Management', multiInstance: false, minWidth: 600, minHeight: 360 },
  { id: 'discover', title: 'Discover servers', description: 'Directory from optional indexers, or connect by hostname.', icon: Compass, category: 'Management', multiInstance: false, minWidth: 560, minHeight: 360 },
  { id: 'connections', title: 'Connections', description: 'Your servers, accounts and connection state.', icon: Server, category: 'Management', multiInstance: false, minWidth: 260, minHeight: 200 },
  { id: 'capabilities', title: 'Server capabilities', description: 'Modules and limits the server negotiated.', icon: SlidersHorizontal, category: 'Management', multiInstance: false, minWidth: 260, minHeight: 200 },
];

const byId = new Map(MODULES.map((m) => [m.id, m]));
export function getModule(id: ModuleId | string): ModuleDefinition {
  const m = byId.get(id as ModuleId);
  if (!m) throw new Error(`Unknown module "${id}"`);
  return m;
}
