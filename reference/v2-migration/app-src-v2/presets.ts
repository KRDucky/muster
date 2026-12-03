/**
 * Workspace presets (design revision v2). Column/group/tab tree in the same shape the
 * prototype uses; LAYOUT-ENGINE.md describes the mapping to Dockview.
 * [columnWidth, [[groupHeight, [moduleOrChannel…]]…]]
 */
export type ModuleRef = string | { type: 'channel'; ch: string } | { type: 'room'; ch: string; room: string } | { type: string; [k: string]: unknown };
export type PresetColumn = [number, [number, ModuleRef[]][]];
export interface WorkspacePreset { id: string; name: string; icon: string; audience: string; columns: PresetColumn[] }

const C = (ch: string) => ({ type: 'channel' as const, ch });
const RM = (ch: string, room: string) => ({ type: 'room' as const, ch, room });

export const PRESETS_V2: WorkspacePreset[] = [
  { id: 'overview', name: 'Personal Overview', icon: 'dashboard', audience: 'Everyone; default', columns: [
    [1.05, [[0.75, ['connections', 'favServers']], [1, ['communities']], [1, ['friends', 'steamFriends', 'invites', 'pending']]]],
    [1.6, [[0.8, ['announce']], [1.25, ['activity', 'unread']]]],
    [1.05, [[1, ['events']], [1, ['voiceRooms', 'live']], [0.75, ['tasks']]]]] },
  { id: 'social', name: 'Community', icon: 'forum', audience: 'Traditional community layout', columns: [
    [0.62, [[1, ['nav']]]], [1.75, [[1, [C('general'), C('announcements'), C('sc-forum')]]]], [1.1, [[1.3, ['members', 'dms']], [0.8, [C('lounge')]]]]] },
  { id: 'gaming', name: 'Compact Gaming', icon: 'sports_esports', audience: 'While playing', columns: [
    [0.95, [[1.4, [C('dive-squad')]], [0.8, ['nav']]]], [1.4, [[1, [C('hd-chat'), C('gdm-squad')]]]], [0.7, [[1, ['members', 'steamFriends']], [0.7, ['events']]]]] },
  { id: 'ops', name: 'Tactical Command', icon: 'military_tech', audience: 'Command, squad, logistics and air nets', columns: [
    [0.85, [[1, ['transmit']], [1, ['opsOverview', 'objectives']]]],
    [0.95, [[1, [RM('fleet-comms', 'cmd')]], [1, [RM('fleet-comms', 'alpha'), RM('fleet-comms', 'bravo')]], [0.8, [RM('fleet-comms', 'logi')]], [0.8, [RM('fleet-comms', 'air')]]]],
    [1.3, [[1.2, [C('sc-chat'), C('announcements')]], [0.9, [C('ops-docs')]]]],
    [0.7, [[1, ['members']], [0.8, [{ type: 'calendar', view: 'agenda' }]]]]] },
  { id: 'streaming', name: 'Streaming & Media', icon: 'live_tv', audience: 'Watching and broadcasting', columns: [
    [2.4, [[1.7, ['player']], [0.85, ['streamBrowser', 'broadcast', C('media')]]]], [1, [[1.4, ['streamChat']], [0.8, ['viewers', 'call', C('lounge')]]]]] },
  { id: 'events', name: 'Productivity', icon: 'event', audience: 'Planning, tasks, polls and forms', columns: [
    [1.8, [[1.35, ['calendar']], [1, ['availability']]]], [1, [[1.1, ['eventDetail', 'tasks']], [1, [C('logistics'), C('polls'), C('ship-roster'), C('op-planning')]]]]] },
  { id: 'docs', name: 'Documentation', icon: 'menu_book', audience: 'Knowledge base editing', columns: [
    [0.62, [[1, ['docTree']]]], [2, [[1, ['docEditor']]]], [0.8, [[0.55, ['toc']], [1, ['comments', 'revisions']], [0.55, ['related']]]]] },
  { id: 'minimal', name: 'Direct Messages', icon: 'chat', audience: 'Minimal DM workspace', columns: [[1, [[1, ['dms']]]]] },
  { id: 'admin', name: 'Community Admin', icon: 'admin_panel_settings', audience: 'Community moderators', columns: [[1, [[1, ['admin']]]]] },
  { id: 'discover', name: 'Server Discovery', icon: 'travel_explore', audience: 'Finding and connecting to servers', columns: [
    [1.6, [[1, ['discover']]]], [0.6, [[1, ['connections']], [0.9, ['capabilities']]]]] },
];
