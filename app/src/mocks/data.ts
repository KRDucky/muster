import type {
  AppNotification, CalendarEvent, FormDefinition, Channel, ChannelType, Community, DocumentNode, ForumPost, ForumThread, GameGroup, Instance,
  LiveStream, MemberApplication, Message, ModerationLogEntry, Poll, Role, TaskItem, User, VoiceRoom,
} from '@/types/models';

// Fixture data for the mock services. Mirrors the HTML design reference.
// UI code must not import this file; only services/container.ts composes the mocks.

const iso = (day: number, hourUtc: number, min = 0) => new Date(Date.UTC(2026, 11, day, hourUtc, min)).toISOString();

export const instances: Instance[] = [
  { id: 'opsnet', host: 'opsnet.eu', name: 'OpsNet', region: 'EU-West', version: '0.9.2', latencyMs: 24, communityCount: 42, userCount: 18400, trustedByUser: true, favorite: true },
  { id: 'frontier', host: 'frontier.zone', name: 'Frontier', region: 'NA-East', version: '0.9.1', latencyMs: 96, communityCount: 118, userCount: 41000, trustedByUser: true, favorite: false },
  { id: 'home', host: 'nas.home.arpa', name: 'Home server', region: 'LAN', version: '0.9.2', latencyMs: 3, communityCount: 1, userCount: 9, trustedByUser: true, favorite: false },
  { id: 'milsim', host: 'milsim.network', name: 'Task Force Halberd', region: 'NA', version: '0.9.0', latencyMs: null, communityCount: 1, userCount: 268, trustedByUser: false, favorite: true },
  { id: 'vega', host: 'vega.community', name: 'Vega', region: 'LATAM', version: '0.6.3', latencyMs: null, communityCount: 4, userCount: 310, trustedByUser: false, favorite: false },
];

const people: [string, User['presence'], string | null][] = [
  ['Kestrel', 'online', 'Playing Star Citizen'], ['Rook', 'online', 'Playing Star Citizen'], ['Vesper', 'online', 'Playing Arma Reforger'],
  ['Halcyon', 'idle', null], ['Mako', 'online', 'Playing Helldivers 2'], ['Juno', 'dnd', 'Playing Star Citizen'], ['Tarn', 'online', 'Playing Arma Reforger'],
  ['Ozzie', 'online', 'Playing Minecraft'], ['Pike', 'online', 'Playing Helldivers 2'], ['Sable', 'idle', null], ['Wren', 'online', 'Playing Minecraft'],
  ['Ash', 'online', 'Playing Star Citizen'], ['Dagny', 'online', 'Playing Star Citizen'], ['Nyx', 'online', 'Playing Helldivers 2'], ['Ferro', 'idle', null],
];
export const users: User[] = people.map(([n, presence, activity]) => ({ id: n.toLowerCase(), handle: n.toLowerCase(), instanceHost: 'opsnet.eu', displayName: n, presence, activity }));
export const ME_ID = 'kestrel';

export const communities: Community[] = [
  { id: 'vgc', instanceId: 'opsnet', name: 'Vanguard Collective', tag: 'VG', description: 'Scheduled multi-game operations with a structured command net.', memberCount: 1840, onlineCount: 312, myRole: 'Officer', recruitment: 'application', games: ['Star Citizen', 'Arma Reforger', 'Helldivers 2'], language: 'English', region: 'EU', featured: true, affiliatedCommunityIds: ['dcm'], voiceQuality: 'broadcast' },
  { id: 'blk', instanceId: 'frontier', name: 'Blockhaus', tag: 'BH', description: 'Long-running Minecraft survival world.', memberCount: 620, onlineCount: 88, myRole: 'Member', recruitment: 'open', games: ['Minecraft'], language: 'English', region: 'NA', featured: false, affiliatedCommunityIds: [], voiceQuality: 'broadcast' },
  { id: 'fnc', instanceId: 'home', name: 'Friday Night Crew', tag: 'FN', description: 'Private group of friends.', memberCount: 9, onlineCount: 5, myRole: 'Owner', recruitment: 'closed', games: ['General'], language: 'English', region: 'EU', featured: false, affiliatedCommunityIds: [], voiceQuality: 'broadcast' },
];

type ChSeed = [id: string, type: ChannelType, topic?: string];
const groupSeed: [communityId: string, groupId: string, name: string, game: string | null, cats: [string, ChSeed[]][]][] = [
  ['vgc', 'vgc-gen', 'Community', null, [['Start here', [['welcome', 'welcome'], ['rules', 'rules'], ['join-application', 'application']]], ['Community', [['announcements', 'announcement'], ['general', 'text', 'Everything that is not game-specific'], ['media', 'media'], ['dispatches', 'blog'], ['events', 'calendar'], ['polls', 'poll'], ['lounge', 'voice'], ['vgc-live', 'stream']]]]],
  ['vgc', 'vgc-sc', 'Star Citizen', 'Star Citizen', [['Org', [['sc-chat', 'text', 'Org chatter and op coordination'], ['sc-forum', 'forum'], ['op-planning', 'scheduling'], ['ship-roster', 'form'], ['logistics', 'list'], ['ops-docs', 'documents'], ['fleet-comms', 'voice']]]]],
  ['vgc', 'vgc-hd', 'Helldivers 2', 'Helldivers 2', [['Super Earth', [['hd-chat', 'text'], ['dive-squad', 'voice']]]]],
  ['blk', 'blk-gen', 'Blockhaus', 'Minecraft', [['Server', [['blk-chat', 'text'], ['build-projects', 'list'], ['blk-voice', 'voice']]]]],
  ['fnc', 'fnc-gen', 'Crew', null, [['Hangout', [['crew-chat', 'text'], ['couch', 'voice']]]]],
];

export const groups: GameGroup[] = groupSeed.map(([communityId, id, name, game, cats]) => ({
  id, communityId, name, game,
  categories: cats.map(([cname, chs], i) => ({ id: `${id}-c${i}`, name: cname, channelIds: chs.map(([cid]) => cid) })),
}));

export const channels: Channel[] = [
  ...groupSeed.flatMap(([communityId, groupId, , , cats]) => cats.flatMap(([, chs], i) => chs.map(([id, type, topic]) => ({
    id, type, name: id, topic: topic ?? '', communityId, groupId, categoryId: `${groupId}-c${i}`, archived: false,
    unreadCount: id === 'sc-chat' || id === 'hd-chat' ? 1 : 0, mentionCount: id === 'sc-chat' ? 1 : 0,
  })))),
  { id: 'dm-rook', type: 'dm', name: 'Rook', topic: '', communityId: null, groupId: null, categoryId: null, archived: false, unreadCount: 1, mentionCount: 0, participantIds: ['kestrel', 'rook'] },
  { id: 'gdm-squad', type: 'group-dm', name: 'Mako, Pike, Nyx', topic: '', communityId: null, groupId: null, categoryId: null, archived: false, unreadCount: 3, mentionCount: 0, participantIds: ['kestrel', 'mako', 'pike', 'nyx'] },
];

let mid = 0;
const msg = (channelId: string, authorId: string, body: string, minutesAgo: number, extra: Partial<Message> = {}): Message => ({
  id: `m${++mid}`, channelId, authorId, body, markup: body.includes('[b]') ? 'bbcode' : 'markdown',
  createdAt: new Date(Date.UTC(2026, 11, 1, 10, 0) - minutesAgo * 60000).toISOString(), editedAt: null, replyToId: null,
  threadReplyCount: 0, pinned: false, reactions: [], attachments: [], embeds: [], ...extra,
});
export const messages: Message[] = [
  msg('sc-chat', 'rook', 'Op Silent Anvil is green for Thursday. Briefing 19:30, wheels up 20:00. :o7:', 760, { pinned: true, reactions: [{ emoji: 'o7', count: 8, byMe: true }] }),
  msg('sc-chat', 'juno', 'Logistics: we need **two** Hull C fueled before briefing.', 750),
  msg('sc-chat', 'dagny', 'First op with you all. What do I need besides the game?', 58),
  msg('sc-chat', 'rook', 'Just this client and a headset. Read `Comms Discipline` before Thursday.', 55, { threadReplyCount: 3 }),
  msg('sc-chat', 'rook', '@Kestrel can you take Bravo lead? Halcyon is on standby.', 12),
  msg('general', 'vesper', 'Reminder: [b]Reforger CQB training[/b] moved to Saturday 18:00.', 230),
  msg('hd-chat', 'mako', 'Major Order is at 62%. Push tonight?', 40, { reactions: [{ emoji: '🔥', count: 4, byMe: false }] }),
  msg('hd-chat', 'pike', '@Kestrel you joining? We need a fourth.', 8),
  msg('media', 'sable', 'Hangar lineup before the op', 300, { attachments: [{ id: 'a1', name: 'hangar_lineup.png', sizeBytes: 2400000, kind: 'image', url: '' }] }),
  msg('media', 'mako', 'Eagle strike clip', 200, { attachments: [{ id: 'a2', name: 'eagle_strike.mp4', sizeBytes: 48200000, kind: 'video', url: '' }] }),
  msg('announcements', 'rook', '**Fleet Week starts December 12.** Two days of joint operations; squad assignments go out on the 10th.', 120, { reactions: [{ emoji: '✅', count: 142, byMe: false }] }),
  msg('dm-rook', 'rook', 'Got a minute before the op? Want to walk through Bravo’s route.', 10),
  msg('gdm-squad', 'mako', 'Dropping in 10', 30),
];

export const voiceRooms: VoiceRoom[] = [
  { id: 'cmd', channelId: 'fleet-comms', name: 'Command', participantIds: ['rook', 'juno'], limit: 6, temporary: false, requiredRole: 'Officer', prioritySpeakerIds: ['rook'] },
  { id: 'alpha', channelId: 'fleet-comms', name: 'Alpha Squad', participantIds: ['ash', 'dagny', 'sable'], limit: 8, temporary: false, requiredRole: null, prioritySpeakerIds: [] },
  { id: 'bravo', channelId: 'fleet-comms', name: 'Bravo Squad', participantIds: ['halcyon'], limit: 8, temporary: false, requiredRole: null, prioritySpeakerIds: [] },
  { id: 'logi', channelId: 'fleet-comms', name: 'Logistics', participantIds: [], limit: 4, temporary: false, requiredRole: null, prioritySpeakerIds: [] },
  { id: 'd1', channelId: 'dive-squad', name: 'Squad 1', participantIds: ['mako', 'pike', 'nyx'], limit: 4, temporary: false, requiredRole: null, prioritySpeakerIds: [] },
  { id: 'l1', channelId: 'lounge', name: 'Lounge', participantIds: ['halcyon'], limit: null, temporary: false, requiredRole: null, prioritySpeakerIds: [] },
  { id: 'b1', channelId: 'blk-voice', name: 'Build crew', participantIds: ['wren', 'ozzie'], limit: null, temporary: false, requiredRole: null, prioritySpeakerIds: [] },
];

export const streams: LiveStream[] = [
  { id: 's1', title: 'Op Silent Anvil, live from the lead cockpit', broadcasterId: 'rook', communityId: 'vgc', channelId: 'vgc-live', method: 'external', provider: 'twitch', publicOnProvider: true, embedUrl: 'https://player.twitch.tv/?channel=example&parent=localhost', viewerCount: 214, game: 'Star Citizen', startedAt: iso(1, 8) },
  { id: 's2', title: 'Reforger night ops, 1st Section POV', broadcasterId: 'tarn', communityId: 'vgc', channelId: null, method: 'relay', provider: 'relay', publicOnProvider: false, embedUrl: null, viewerCount: 38, game: 'Arma Reforger', startedAt: iso(1, 9) },
  { id: 's3', title: 'Mega-base build, day 41', broadcasterId: 'wren', communityId: 'blk', channelId: null, method: 'external', provider: 'youtube', publicOnProvider: true, embedUrl: null, viewerCount: 122, game: 'Minecraft', startedAt: iso(1, 7) },
  { id: 's4', title: 'Squad 1 dive, screen share', broadcasterId: 'mako', communityId: 'vgc', channelId: null, method: 'p2p', provider: 'p2p', publicOnProvider: false, embedUrl: null, viewerCount: 3, game: 'Helldivers 2', startedAt: iso(1, 9, 40) },
];

/** One occurrence as the server lists it (mock events don't repeat beyond the one shown). */
const occ = (e: Omit<CalendarEvent, 'occurrenceStart' | 'occurrenceEnd' | 'waitlistCount' | 'myWaitlistPosition' | 'channelId' | 'timeZone'> & { channelId?: string | null }): CalendarEvent => ({
  channelId: 'events', timeZone: 'Europe/Berlin', waitlistCount: 0, myWaitlistPosition: null, ...e,
  occurrenceStart: e.start, occurrenceEnd: new Date(Date.parse(e.start) + e.durationMinutes * 60_000).toISOString(),
});
const weekly = { frequency: 'weekly' as const, interval: 1, until: null, count: null };
export const events: CalendarEvent[] = [
  occ({ id: 'e1', title: 'Op Silent Anvil', description: 'Combined fleet escort from Stanton to Pyro II.', communityId: 'vgc', start: iso(3, 19), durationMinutes: 180, recurrence: null, location: 'Fleet Comms · Command', hostId: 'rook', participantLimit: 24, goingCount: 17, maybeCount: 4, myRsvp: 'going' }),
  occ({ id: 'e2', title: 'Reforger CQB training', description: 'Room clearing drills.', communityId: 'vgc', start: iso(5, 17), durationMinutes: 120, recurrence: weekly, location: 'Platoon Net', hostId: 'vesper', participantLimit: 16, goingCount: 11, maybeCount: 2, myRsvp: null }),
  occ({ id: 'e3', title: 'Major Order push', description: 'Two squads back-to-back.', communityId: 'vgc', start: iso(1, 20), durationMinutes: 120, recurrence: null, location: 'Dive Squad', hostId: 'mako', participantLimit: 8, goingCount: 6, maybeCount: 1, myRsvp: 'maybe' }),
  occ({ id: 'e4', title: 'Build night #12', description: 'Spawn rebuild, phase 3.', communityId: 'blk', channelId: 'blk-events', start: iso(4, 18, 30), durationMinutes: 180, recurrence: weekly, location: 'Build crew', hostId: 'wren', participantLimit: null, goingCount: 9, maybeCount: 3, myRsvp: null }),
  occ({ id: 'e7', title: 'Fleet Week · Day 1', description: 'Joint operations across all game groups.', communityId: 'vgc', start: iso(12, 17), durationMinutes: 300, recurrence: null, location: 'Fleet Comms', hostId: 'rook', participantLimit: 60, goingCount: 44, maybeCount: 9, myRsvp: null }),
];

export const documents: DocumentNode[] = [
  { id: 'ops-handbook', spaceId: 'ops-docs', parentId: null, title: 'Operations Handbook', status: 'published', revision: 14, position: 0, updatedAt: iso(1, 9), publishedAt: iso(1, 9) },
  { id: 'comms', spaceId: 'ops-docs', parentId: 'ops-handbook', title: 'Comms Discipline', status: 'published', revision: 3, position: 0, updatedAt: iso(1, 9, 12), publishedAt: iso(1, 9, 12) },
  { id: 'sop-hlz', spaceId: 'ops-docs', parentId: 'ops-handbook', title: 'SOP: Hot Landing Zones', status: 'draft', revision: 1, position: 1, updatedAt: iso(30, 12), publishedAt: null },
];
export const documentBodies: Record<string, string> = {
  'ops-handbook': '# Operations Handbook\n\nRead [Comms Discipline](doc:comms) first.',
  comms: '# Comms Discipline\n\nClear radio traffic keeps operations moving.\n\n## Net structure\n\n| Net | Who talks |\n| --- | --- |\n| Command | Squad leads |\n| Squad | Members |\n\n## Push-to-talk\n\n- Bind PTT to a mouse side button.\n- Keep transmissions under ten seconds.\n\n```\nCONTACT  <bearing> <distance> <type>\n```\n',
  'sop-hlz': '# SOP: Hot Landing Zones\n\nDraft.',
  welcome: '# Welcome to Vanguard Collective\n\nWe run scheduled operations across several games. Pick the game groups you play, read the rules, and say hello in #general.',
  rules: '# Community rules\n\n## Conduct\n\n1. Be respectful in text and voice.\n2. Keep content safe for work.\n\n## Operations\n\n1. Follow comms discipline on operational nets.\n2. RSVP honestly.',
  dispatches: '# Op Iron Lantern: after-action report\n\nIron Lantern was our largest op so far: 31 pilots across four squads.',
};
export const forms: FormDefinition[] = [
  { id: 'fm-apply', channelId: 'join-application', title: 'Join application', description: 'Answers go to Vanguard Collective moderators on opsnet.eu only.', kind: 'application', responseCount: 3, myResponse: null, myStatus: null, fields: [
    { id: 'handle', label: 'In-game handle', kind: 'text', required: true },
    { id: 'game', label: 'Main game', kind: 'choice', required: true, options: ['Star Citizen', 'Arma Reforger', 'Helldivers 2'] },
    { id: 'tz', label: 'Time zone', kind: 'text', required: true, help: 'So we can schedule you' },
    { id: 'why', label: 'Why do you want to join?', kind: 'textarea', required: true, minLength: 10 },
  ] },
  { id: 'fm-roster', channelId: 'ship-roster', title: 'Fleet Week ship roster', description: 'Tell logistics what you are bringing.', kind: 'form', responseCount: 38, myResponse: null, myStatus: null, fields: [
    { id: 'ship', label: 'Ship', kind: 'text', required: true },
    { id: 'role', label: 'Your role', kind: 'choice', required: true, options: ['Pilot', 'Gunner', 'Medic', 'Engineer'] },
  ] },
];

export const threads: ForumThread[] = [
  { id: 'f1', channelId: 'sc-forum', title: 'Recommended loadouts for C2 cargo runs', tags: ['Guide'], authorId: 'juno', replyCount: 2, lastActivityAt: iso(1, 7), pinned: true, locked: false },
  { id: 'f3', channelId: 'sc-forum', title: 'Bug: quantum spool desync after patch', tags: ['Bug'], authorId: 'sable', replyCount: 1, lastActivityAt: iso(30, 9), pinned: false, locked: true },
];
export const forumPosts: ForumPost[] = [
  { id: 'fp1', number: 1, threadId: 'f1', authorId: 'juno', body: 'C2 runs: **two** shield generators, keep one gunner seat filled. Post your loadout below.', markup: 'markdown', createdAt: iso(29, 18), editedAt: null, replyToId: null },
  { id: 'fp2', number: 2, threadId: 'f1', authorId: 'ash', body: 'Running grade A coolers helps with the heat on long hauls.', markup: 'markdown', createdAt: iso(30, 10), editedAt: null, replyToId: 'fp1' },
  { id: 'fp3', number: 3, threadId: 'f1', authorId: 'rook', body: 'Pinned. [b]Read before Fleet Week.[/b]', markup: 'bbcode', createdAt: iso(1, 7), editedAt: null, replyToId: null },
  { id: 'fp4', number: 1, threadId: 'f3', authorId: 'sable', body: 'Spool desyncs when the party leader jumps first. Repro steps in the issue tracker.', markup: 'markdown', createdAt: iso(29, 9), editedAt: null, replyToId: null },
  { id: 'fp5', number: 2, threadId: 'f3', authorId: 'juno', body: 'Fixed in the latest patch. Locking.', markup: 'markdown', createdAt: iso(30, 9), editedAt: null, replyToId: null },
];
export const tasks: TaskItem[] = [
  { id: 'l1', channelId: 'logistics', creatorId: 'rook', title: 'Fuel Hull C #1', assigneeId: 'ash', due: '2026-12-17', priority: 'high', done: true },
  { id: 'l2', channelId: 'logistics', creatorId: 'rook', title: 'Fuel Hull C #2', assigneeId: 'kestrel', due: '2026-12-17', priority: 'high', done: false },
  { id: 'l5', channelId: 'logistics', creatorId: 'rook', title: 'Assign fighter escort pairs', assigneeId: 'rook', due: '2026-12-17', priority: 'high', done: false },
];
export const polls: Poll[] = [
  { id: 'p1', channelId: 'polls', question: 'Which ship should headline Fleet Week?', authorId: 'rook', options: [{ label: 'Idris-P', votes: 41 }, { label: 'Polaris', votes: 63 }, { label: 'Javelin', votes: 22 }], totalVotes: 126, myVote: null, closesAt: iso(3, 0), closed: false },
];
export const notifications: AppNotification[] = [
  { id: 'n1', kind: 'mention', title: 'Rook mentioned you in #sc-chat', body: '@Kestrel can you take Bravo lead?', createdAt: iso(1, 9, 48), read: false, snoozedUntil: null, target: { channelId: 'sc-chat' } },
  { id: 'n2', kind: 'dm', title: 'Rook', body: 'Got a minute before the op?', createdAt: iso(1, 9, 50), read: false, snoozedUntil: null, target: { channelId: 'dm-rook' } },
  { id: 'n5', kind: 'event', title: 'Op Silent Anvil in 2 days', body: 'Thu 20:00 CET · You are going', createdAt: iso(1, 9), read: false, snoozedUntil: null, target: { eventId: 'e1' } },
  { id: 'n4', kind: 'live', title: 'Wren is live on YouTube', body: 'Mega-base build, day 41', createdAt: iso(1, 9, 35), read: true, snoozedUntil: null, target: { streamId: 's3' } },
];
/** Server order: 0 is the default role every member holds; higher outranks lower. */
export const roles: Role[] = [
  { id: 'owner', communityId: 'vgc', name: 'Owner', color: 'oklch(0.8 0.12 80)', position: 3, memberCount: 1, groupId: null, permissions: ['*'] },
  { id: 'officer', communityId: 'vgc', name: 'Officer', color: 'var(--mu-accent)', position: 2, memberCount: 14, groupId: null, permissions: ['channels.manage', 'members.kick', 'voice.moderate'] },
  { id: 'sc-pilot', communityId: 'vgc', name: 'SC · Pilot', color: 'oklch(0.74 0.11 250)', position: 1, memberCount: 412, groupId: 'vgc-sc', permissions: ['voice.whisper'] },
  { id: 'member', isDefault: true, communityId: 'vgc', name: 'Member', color: 'var(--mu-text-2)', position: 0, memberCount: 1690, groupId: null, permissions: ['channels.view'] },
];
export const applications: MemberApplication[] = [
  { id: 'ap1', communityId: 'vgc', applicantName: 'Marlow', game: 'Arma Reforger', timezone: 'EST', submittedAt: iso(1, 5), status: 'pending', answers: [{ question: 'Why do you want to join?', answer: 'Looking for a platoon that trains.' }] },
];
export const modLog: ModerationLogEntry[] = [
  { id: 'ml1', at: iso(1, 8, 12), moderatorId: 'juno', action: 'Timed out', target: 'Corvid', reason: '24 h · spam in #general' },
];
