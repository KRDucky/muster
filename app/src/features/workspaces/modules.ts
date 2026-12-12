import type { ModuleDefinition, ModuleId } from '@/types/workspace';

/**
 * Module metadata: one entry per dockable panel type. No React components here, so layout code and
 * presets can import it without pulling in every panel (and without import cycles back through
 * features/workspaces/actions). Components live in registry.tsx.
 * Server capability requirements live in types/capabilities.ts (PANEL_MODULE).
 */
export const MODULES: ModuleDefinition[] = [
  { id: 'navigator', title: 'Navigator', multiInstance: false, minWidth: 220, minHeight: 200 },
  { id: 'channel', title: 'Channel', multiInstance: true, minWidth: 320, minHeight: 220, getTitle: (p) => p.channelId ?? 'Channel' },
  { id: 'forum-board', title: 'Forums', multiInstance: false, minWidth: 320, minHeight: 220 },
  { id: 'direct-messages', title: 'Direct messages', multiInstance: true, minWidth: 340, minHeight: 240 },
  { id: 'voice-room', title: 'Voice room', multiInstance: true, minWidth: 240, minHeight: 160, getTitle: (p) => p.roomId ?? 'Room' },
  { id: 'transmit-targets', title: 'Transmit targets', multiInstance: false, minWidth: 260, minHeight: 200 },
  { id: 'call', title: 'Video call', multiInstance: false, minWidth: 360, minHeight: 240 },
  { id: 'members', title: 'Members', multiInstance: false, minWidth: 220, minHeight: 160 },
  { id: 'friends', title: 'Friends', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'steam-friends', title: 'Steam friends', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'communities', title: 'Communities', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'activity', title: 'Activity', multiInstance: false, minWidth: 260, minHeight: 160 },
  { id: 'unread', title: 'Unread', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'home-overview', title: 'Overview', multiInstance: false, minWidth: 260, minHeight: 160 },
  { id: 'upcoming-events', title: 'Upcoming events', multiInstance: false, minWidth: 260, minHeight: 160 },
  { id: 'active-voice', title: 'Active voice rooms', multiInstance: false, minWidth: 260, minHeight: 140 },
  { id: 'live-now', title: 'Live now', multiInstance: false, minWidth: 260, minHeight: 140 },
  { id: 'invitations', title: 'Invitations', multiInstance: false, minWidth: 240, minHeight: 140 },
  { id: 'announcements', title: 'Announcements', multiInstance: false, minWidth: 300, minHeight: 140 },
  { id: 'my-tasks', title: 'My tasks', multiInstance: false, minWidth: 240, minHeight: 140 },
  { id: 'notifications', title: 'Notifications', multiInstance: false, minWidth: 300, minHeight: 200 },
  { id: 'stream-player', title: 'Stream player', multiInstance: true, minWidth: 440, minHeight: 260 },
  { id: 'stream-chat', title: 'Stream chat', multiInstance: false, minWidth: 260, minHeight: 200 },
  { id: 'stream-browser', title: 'Stream browser', multiInstance: false, minWidth: 280, minHeight: 160 },
  { id: 'viewers', title: 'Viewers', multiInstance: false, minWidth: 220, minHeight: 140 },
  { id: 'broadcast', title: 'Broadcast', multiInstance: false, minWidth: 320, minHeight: 240 },
  { id: 'calendar', title: 'Calendar', multiInstance: true, minWidth: 440, minHeight: 300, defaultParams: { calendarView: 'month' } },
  { id: 'availability', title: 'Availability', multiInstance: false, minWidth: 380, minHeight: 260 },
  { id: 'event-details', title: 'Event details', multiInstance: false, minWidth: 280, minHeight: 240 },
  { id: 'operation', title: 'Operation', multiInstance: false, minWidth: 260, minHeight: 200 },
  { id: 'objectives', title: 'Objectives', multiInstance: false, minWidth: 260, minHeight: 160 },
  { id: 'document-tree', title: 'Documents', multiInstance: false, minWidth: 220, minHeight: 200 },
  { id: 'document-editor', title: 'Editor', multiInstance: true, minWidth: 440, minHeight: 300 },
  { id: 'document-outline', title: 'Contents', multiInstance: false, minWidth: 200, minHeight: 120 },
  { id: 'document-revisions', title: 'Revisions', multiInstance: false, minWidth: 240, minHeight: 140 },
  { id: 'document-comments', title: 'Comments', multiInstance: false, minWidth: 240, minHeight: 160 },
  { id: 'document-related', title: 'Related', multiInstance: false, minWidth: 200, minHeight: 120 },
  { id: 'administration', title: 'Administration', multiInstance: false, minWidth: 600, minHeight: 360 },
  { id: 'discover', title: 'Discover servers', multiInstance: false, minWidth: 560, minHeight: 360 },
  { id: 'connections', title: 'Connections', multiInstance: false, minWidth: 260, minHeight: 200 },
  { id: 'capabilities', title: 'Server capabilities', multiInstance: false, minWidth: 260, minHeight: 200 },
];

const byId = new Map(MODULES.map((m) => [m.id, m]));
export function getModule(id: ModuleId | string): ModuleDefinition {
  const m = byId.get(id as ModuleId);
  if (!m) throw new Error(`Unknown module "${id}"`);
  return m;
}
