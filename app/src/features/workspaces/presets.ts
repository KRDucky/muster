import { CalendarDays, Compass, Crosshair, Gamepad2, LayoutDashboard, BookOpen, MessagesSquare, Radio, Shield, Square } from 'lucide-react';
import type { WorkspacePreset } from '@/types/workspace';

/**
 * Default workspaces. Pure data: each preset is columns → stacked groups → tabbed panels,
 * all referencing modules from the registry. No preset has its own components.
 */
export const PRESETS: WorkspacePreset[] = [
  { id: 'overview', name: 'Personal Overview', icon: LayoutDashboard, description: 'Dashboard across every server and community you belong to.', columns: [
    { size: 1, groups: [{ size: 0.75, panels: [{ module: 'connections' }] }, { size: 1.05, panels: [{ module: 'communities' }] }, { size: 1, panels: [{ module: 'friends' }, { module: 'steam-friends' }, { module: 'invitations' }] }] },
    { size: 1.6, groups: [{ size: 0.8, panels: [{ module: 'announcements' }] }, { size: 1.25, panels: [{ module: 'activity' }, { module: 'unread' }] }] },
    { size: 1.05, groups: [{ size: 1, panels: [{ module: 'upcoming-events' }] }, { size: 1, panels: [{ module: 'active-voice' }, { module: 'live-now' }] }, { size: 0.75, panels: [{ module: 'my-tasks' }] }] },
  ] },
  { id: 'social', name: 'Community', icon: MessagesSquare, description: 'Channels, conversations and friends.', columns: [
    { size: 0.62, groups: [{ size: 1, panels: [{ module: 'navigator' }] }] },
    { size: 1.75, groups: [{ size: 1, panels: [{ module: 'channel', params: { channelId: 'general' } }] }] },
    { size: 1.1, groups: [{ size: 1.3, panels: [{ module: 'direct-messages' }] }, { size: 0.8, panels: [{ module: 'friends' }, { module: 'channel', params: { channelId: 'lounge' } }] }] },
  ] },
  { id: 'gaming', name: 'Compact Gaming', icon: Gamepad2, description: 'Compact voice, squad and game chat.', columns: [
    { size: 0.95, groups: [{ size: 1.4, panels: [{ module: 'channel', params: { channelId: 'dive-squad' } }] }, { size: 0.8, panels: [{ module: 'navigator' }] }] },
    { size: 1.4, groups: [{ size: 1, panels: [{ module: 'channel', params: { channelId: 'hd-chat' } }, { module: 'channel', params: { channelId: 'gdm-squad' } }] }] },
    { size: 0.7, groups: [{ size: 1, panels: [{ module: 'members' }] }, { size: 0.7, panels: [{ module: 'upcoming-events' }] }] },
  ] },
  { id: 'ops', name: 'Tactical Command', icon: Crosshair, description: 'Transmit targets, several voice rooms, objectives and command chat.', columns: [
    { size: 0.85, groups: [{ size: 1, panels: [{ module: 'transmit-targets' }] }, { size: 0.85, panels: [{ module: 'operation' }, { module: 'objectives' }] }] },
    { size: 0.95, groups: [{ size: 1, panels: [{ module: 'voice-room', params: { channelId: 'fleet-comms', roomId: 'cmd' } }] }, { size: 1, panels: [{ module: 'voice-room', params: { channelId: 'fleet-comms', roomId: 'alpha' } }] }, { size: 1, panels: [{ module: 'voice-room', params: { channelId: 'fleet-comms', roomId: 'bravo' } }, { module: 'channel', params: { channelId: 'fleet-comms' } }] }] },
    { size: 1.3, groups: [{ size: 1.2, panels: [{ module: 'channel', params: { channelId: 'sc-chat' } }, { module: 'channel', params: { channelId: 'announcements' } }] }, { size: 0.9, panels: [{ module: 'channel', params: { channelId: 'ops-docs' } }] }] },
    { size: 0.75, groups: [{ size: 1, panels: [{ module: 'members' }] }, { size: 0.8, panels: [{ module: 'calendar', params: { calendarView: 'agenda' } }] }] },
  ] },
  { id: 'streaming', name: 'Streaming & Media', icon: Radio, description: 'Large player, stream chat and broadcast controls.', columns: [
    { size: 2.4, groups: [{ size: 1.7, panels: [{ module: 'stream-player' }] }, { size: 0.85, panels: [{ module: 'stream-browser' }, { module: 'broadcast' }] }] },
    { size: 1, groups: [{ size: 1.4, panels: [{ module: 'stream-chat' }] }, { size: 0.8, panels: [{ module: 'viewers' }, { module: 'channel', params: { channelId: 'lounge' } }] }] },
  ] },
  { id: 'events', name: 'Productivity', icon: CalendarDays, description: 'Calendar, availability, RSVPs, tasks and polls.', columns: [
    { size: 1.8, groups: [{ size: 1.35, panels: [{ module: 'calendar' }] }, { size: 1, panels: [{ module: 'availability' }] }] },
    { size: 1, groups: [{ size: 1.1, panels: [{ module: 'event-details' }] }, { size: 1, panels: [{ module: 'channel', params: { channelId: 'polls' } }, { module: 'channel', params: { channelId: 'logistics' } }, { module: 'channel', params: { channelId: 'ship-roster' } }] }] },
  ] },
  { id: 'docs', name: 'Documentation', icon: BookOpen, description: 'Knowledge base with outline, comments and history.', columns: [
    { size: 0.62, groups: [{ size: 1, panels: [{ module: 'document-tree' }] }] },
    { size: 2, groups: [{ size: 1, panels: [{ module: 'document-editor', params: { documentId: 'comms' } }] }] },
    { size: 0.8, groups: [{ size: 0.55, panels: [{ module: 'document-outline' }] }, { size: 1, panels: [{ module: 'document-comments' }, { module: 'document-revisions' }] }, { size: 0.55, panels: [{ module: 'document-related' }] }] },
  ] },
  { id: 'admin', name: 'Community Admin', icon: Shield, description: 'Members, roles, channels and moderation.', columns: [{ size: 1, groups: [{ size: 1, panels: [{ module: 'administration' }] }] }] },
  { id: 'discover', name: 'Server Discovery', icon: Compass, description: 'Find servers through optional indexers or connect by address.', columns: [
    { size: 1.6, groups: [{ size: 1, panels: [{ module: 'discover' }] }] },
    { size: 0.6, groups: [{ size: 1, panels: [{ module: 'connections' }] }, { size: 0.9, panels: [{ module: 'capabilities' }] }] },
  ] },
  { id: 'minimal', name: 'Minimal / Focus', icon: Square, description: 'One panel, nothing else. Pick the module from its tab menu.', columns: [{ size: 1, groups: [{ size: 1, panels: [{ module: 'channel', params: { channelId: 'sc-chat' } }] }] }] },
];

export const getPreset = (id: string | null | undefined): WorkspacePreset => PRESETS.find((p) => p.id === id) ?? PRESETS[0]!;
