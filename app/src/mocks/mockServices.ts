import type { AccountSession, IconTarget, Services, RealtimeEvent, ConnectionState, RegisterResult, ServerAccount, SignInResult, SteamState } from '@/services/types';
import type { Attachment, Availability, Category, Channel, Community, Id, DocumentComment, DocumentNode, DocumentRevisionContent, Emote, FormDefinition, FormResponse, GameGroup, Message, Poll, Role, TaskItem } from '@/types/models';
import PERMISSIONS from './permissions.json';
import { ApiError } from '@/services/http/client';
import type { ServerConnectionState } from '@/types/capabilities';

/** Sample servers older than 0.8 stand in for one this client does not support. */
const isCompatible = (version: string) => !/^0\.[0-7]\./.test(version);
import * as d from './data';
import * as srv from './serverData';
import { PASSWORD_MIN, passwordLength } from '@/features/servers/authForms';
import { parseInvite } from '@/lib/inviteLink';
import { STARTER_KINDS } from './starterKinds';

/**
 * In-memory mock of the backend. Every call is async with jittered latency so
 * loading states are exercised. Set `?mockFail=messaging` in the URL to make a
 * service reject (exercises error states).
 */

const latency = () => new Promise<void>((r) => setTimeout(r, 120 + Math.random() * 260));
const failing = () => new URLSearchParams(location.search).get('mockFail')?.split(',') ?? [];
async function call<T>(service: string, fn: () => T): Promise<T> {
  await latency();
  if (failing().includes(service)) throw new Error(`Mock ${service} service unavailable`);
  return structuredClone(fn());
}
const notFound = (what: string): never => { throw new Error(`${what} not found`); };
/** Refusals in the server's shape (server/src/api/error.rs); 409s in its words. */
const invalid = (fields: Record<string, string>): never => { throw new ApiError('validation_failed', 'One or more fields are invalid', 400, fields); };
const conflict = (message: string): never => { throw new ApiError('conflict', message, 409); };
const forbidden = (): never => { throw new ApiError('forbidden', 'You do not have permission to do that', 403); };
const staleRevision = (): never => { throw new ApiError('revision_conflict', 'Someone saved a newer revision', 409); };
let seq = 1000;
/** Mock invite codes → community ids. */
const invites = new Map<string, string>();
const rulesAccepted = new Map<string, number>();
const nextId = (p: string) => `${p}${++seq}`;
/** Mock emote and file pictures: the name on a tile. */
const placeholderSvg = (label: string) => `<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" rx="8" fill="#2a6f6a"/><text x="32" y="38" font-size="14" text-anchor="middle" fill="#fff" font-family="sans-serif">${label.replace(/[^\w]/g, '')}</text></svg>`;

export function createMockServices(): Services {
  const db = structuredClone({ ...d, ...srv });
  // Forums, as server/src/messages/forum.rs: fixed post numbers, 25 topics and 20 posts a page, a read marker per topic.
  const TOPICS_PER_PAGE = 25;
  const POSTS_PER_PAGE = 20;
  const forumReads = new Map<string, number>();
  const postsOf = (threadId: string) => db.forumPosts.filter((p) => p.threadId === threadId).sort((a, b) => a.number - b.number);
  const nextNumber = (threadId: string) => Math.max(0, ...db.forumPosts.filter((p) => p.threadId === threadId).map((p) => p.number)) + 1;
  const firstUnread = (threadId: string) => postsOf(threadId).find((p) => p.number > (forumReads.get(threadId) ?? 0) && p.authorId !== d.ME_ID)?.number ?? null;
  /** A role name as the server takes it (roles.rs `validate`): trimmed, 1 to 40 characters on one line. */
  const roleName = (name: string) => {
    const trimmed = name.trim();
    if (!trimmed || [...trimmed].length > 40 || /[\u0000-\u001f\u007f]/.test(trimmed)) invalid({ name: 'Must be 1 to 40 characters without control characters' });
    return trimmed;
  };
  /** A new role just above the default one, as the server makes it. */
  function addRole(communityId: Id, input: { name: string; color: string; permissions: string[]; groupId: Id | null }): Role {
    for (const r of db.roles) if (r.communityId === communityId && r.position >= 1) r.position += 1;
    const role: Role = { id: nextId('r'), communityId, groupId: input.groupId, name: input.name, color: /^#[0-9a-f]{6}$/i.test(input.color) ? input.color : 'var(--mu-text-2)', position: 1, memberCount: 0, permissions: [...input.permissions] };
    db.roles.push(role);
    return role;
  }
  const serverState: Record<string, ServerConnectionState> = { ...srv.initialConnectionState };
  const uploads = new Map<string, { attachment: Attachment; blob: Blob }>();
  /** Form responses by channel. */
  const responses = new Map<string, FormResponse[]>();
  const managesChannel = (channelId: Id) => db.communities.find((c) => c.id === db.channels.find((ch) => ch.id === channelId)?.communityId)?.myRole === 'Owner';
  // The mock's emotes, in every community ('*'); pictures are drawn from the name.
  let emotes: Emote[] = ['o7', 'gg', 'pog', 'hullc', 'salute'].map((name) => ({ id: `emote-${name}`, communityId: '*', name, animated: false }));
  const emoteBlobs = new Map<string, Blob>();
  const iconBlobs = new Map<string, Blob>();
  const iconOwner = ({ communityId, groupId }: IconTarget): { iconId?: string | null } => (groupId
    ? db.groups.find((g) => g.id === groupId && g.communityId === communityId) ?? notFound('Group')
    : db.communities.find((c) => c.id === communityId) ?? notFound('Community'));
  const serverSubs = new Set<(id: string, st: ServerConnectionState) => void>();
  const setServerState = (id: string, st: ServerConnectionState) => { serverState[id] = st; serverSubs.forEach((f) => f(id, st)); return st; };
  const mockAccount = (serverId: string, username: string, displayName: string, twoFactor: boolean): ServerAccount => ({ serverId, userId: `u-${serverId}`, displayName, username: username.toLowerCase(), email: null, twoFactor, isInstanceAdmin: serverId === 'home' });
  const accounts = new Map<string, ServerAccount>(['opsnet', 'frontier', 'home'].map((id) => [id, mockAccount(id, 'kestrel', 'Kestrel', id === 'opsnet')]));
  let steam: SteamState = 'disconnected';
  const hostOf = (input: string) => input.trim().replace(/^https?:\/\//, '').split('/')[0]?.toLowerCase() ?? '';
  const availability = new Map<string, Set<string>>();
  const attendance = new Map<string, Set<string>>();
  const listeners = new Set<(e: RealtimeEvent) => void>();
  let conn: ConnectionState = 'online';
  let acceptNewDirect = true;
  const emit = (e: RealtimeEvent) => listeners.forEach((l) => l(e));
  /** Member ids of communities made in this mock; the seeded ones have every mock user. */
  const memberIds = new Map<Id, Id[]>();
  /** A group's channels without a category, under "Channels" as the live client shows them. */
  const looseOf = (group: GameGroup): Category => {
    const id = `${group.id}#uncategorized`;
    let loose = group.categories.find((c) => c.id === id);
    if (!loose) { loose = { id, name: 'Channels', channelIds: [] }; group.categories.push(loose); }
    return loose;
  };
  const groupOf = (c: Channel) => db.groups.find((g) => g.id === c.groupId) ?? db.groups.find((g) => g.categories.some((x) => x.channelIds.includes(c.id)));
  /** Revisions per document, newest first, starting from the seeded text. */
  /** The position below the last page of a level (`except` leaves out the page being moved). */
  const bottomOf = (space: Id, parent: Id | null, except?: Id) => db.documents.filter((x) => x.spaceId === space && x.parentId === parent && x.id !== except).reduce((top, x) => Math.max(top, x.position + 1), 0);
  const revisions = new Map<Id, DocumentRevisionContent[]>();
  const historyOf = (id: Id) => {
    let list = revisions.get(id);
    if (!list) {
      const n = db.documents.find((x) => x.id === id) ?? notFound('Document');
      list = [{ revision: n.revision, authorId: 'juno', createdAt: n.updatedAt, note: '', markdown: db.documentBodies[id] ?? '' }];
      revisions.set(id, list);
    }
    return list;
  };
  const docComments: (DocumentComment & { docId: Id })[] = [{ docId: 'comms', id: 'dc1', authorId: 'rook', anchor: 'Whispers and broadcasts', body: 'Should we mention the Commander can mute a net?', createdAt: new Date().toISOString() }];
  const plainComment = ({ docId: _doc, ...c }: DocumentComment & { docId: Id }): DocumentComment => c;
  const pageRevisions = new Map<Id, number>();
  const pageRevision = (channelId: Id) => pageRevisions.get(channelId) ?? (db.documentBodies[channelId] ? 1 : 0);
  const patchMessage = (id: string, fn: (m: Message) => void) => {
    const m = db.messages.find((x) => x.id === id) ?? notFound('Message');
    fn(m);
    emit({ type: 'message.updated', message: structuredClone(m) });
    return m;
  };

  // Dev helper: window.__muster.setConnection('reconnecting')
  (window as unknown as { __muster?: object }).__muster = {
    setConnection(s: ConnectionState) { conn = s; emit({ type: 'connection.state', state: s }); },
  };

  return {
    identity: {
      me: () => call('identity', () => db.users.find((u) => u.id === d.ME_ID) ?? notFound('User')),
      getUsers: (ids) => call('identity', () => db.users.filter((u) => ids.includes(u.id))),
      setPresence: (p) => call('identity', () => { const me = db.users.find((u) => u.id === d.ME_ID); if (me) me.presence = p; }),
    },
    communities: {
      setVoiceQuality: (communityId, preset) => call('communities', () => {
        const c = db.communities.find((x) => x.id === communityId) ?? notFound(`Community ${communityId}`);
        c.voiceQuality = preset;
        return c;
      }),
      listInstances: () => call('communities', () => db.instances),
      listMyCommunities: () => call('communities', () => db.communities),
      getGroups: (cid) => call('communities', () => db.groups.filter((g) => g.communityId === cid)),
      getChannels: (cid) => call('communities', () => db.channels.filter((c) => c.communityId === cid)),
      getChannel: (id) => call('communities', () => db.channels.find((c) => c.id === id) ?? notFound('Channel')),
      listDirectChannels: () => call('communities', () => db.channels.filter((c) => c.communityId === null)),
      openDirect: (_serverId, userId) => call('communities', () => {
        const found = db.channels.find((c) => c.communityId === null && c.participantIds?.includes(userId));
        if (found) return found;
        const user = db.users.find((u) => u.id === userId);
        const c: Channel = { id: nextId('dm'), type: 'dm', name: user?.displayName ?? 'Conversation', topic: '', communityId: null, groupId: null, categoryId: null, archived: false, unreadCount: 0, mentionCount: 0, participantIds: [d.ME_ID, userId] };
        db.channels.unshift(c);
        return c;
      }),
      listMembers: (cid) => call('communities', () => {
        if (!db.communities.some((c) => c.id === cid)) notFound('Community');
        const ids = memberIds.get(cid);
        return ids ? db.users.filter((u) => ids.includes(u.id)) : db.users;
      }),
      getMyPermissions: () => call('communities', () => ['*']),
      markRead: (id) => call('communities', () => { const c = db.channels.find((x) => x.id === id); if (c) { c.unreadCount = 0; c.mentionCount = 0; } }),
      createCommunity: (serverId, input) => call('communities', () => {
        const c: Community = { id: nextId('k'), instanceId: serverId, name: input.name, tag: input.tag.toUpperCase(), description: input.description, memberCount: 1, onlineCount: 1, myRole: 'Owner', recruitment: 'closed', games: [], language: '', region: '', featured: false, affiliatedCommunityIds: [], voiceQuality: 'standard' };
        db.communities.push(c);
        memberIds.set(c.id, [d.ME_ID]);
        const group: (typeof db.groups)[number] = { id: nextId('g'), communityId: c.id, name: 'Community', game: null, categories: [] };
        db.groups.push(group);
        for (const category of STARTER_KINDS.find((k) => k.id === input.kind)?.categories ?? []) {
          const cat = { id: nextId('cat'), name: category.name, channelIds: [] as Id[] };
          group.categories.push(cat);
          for (const ch of category.channels) {
            const made: Channel = { id: nextId('c'), type: ch.type, name: ch.name, topic: '', communityId: c.id, groupId: group.id, categoryId: cat.id, archived: false, unreadCount: 0, mentionCount: 0 };
            db.channels.push(made);
            cat.channelIds.push(made.id);
          }
        }
        return c;
      }),
      listKinds: () => call('communities', () => STARTER_KINDS),
      createInvite: (communityId) => call('communities', () => {
        const c = db.communities.find((x) => x.id === communityId) ?? notFound('Community');
        const code = `mock${nextId('')}`;
        invites.set(code, c.id);
        const host = db.instances.find((i) => i.id === c.instanceId)?.host ?? 'mock.example';
        return { code, link: `https://${host}/invite/${code}` };
      }),
      previewInvite: (_serverId, code) => call('communities', () => {
        const c = db.communities.find((x) => x.id === invites.get(code)) ?? notFound('Invite');
        return { communityName: c.name, communityTag: c.tag ?? '', serverName: 'Muster', registration: 'open', usable: true };
      }),
      leaveCommunity: (cid) => call('communities', () => { db.communities = db.communities.filter((c) => c.id !== cid); }),
      joinByInvite: (input) => call('communities', () => {
        const invite = parseInvite(input);
        const id = invite ? invites.get(invite.code) : undefined;
        if (!id) throw new Error('This invite is unknown, used up, expired or revoked.');
        const members = memberIds.get(id);
        if (members && !members.includes(d.ME_ID)) members.push(d.ME_ID);
        return db.communities.find((x) => x.id === id) ?? notFound('Community');
      }),
      createChannel: (communityId, input) => call('communities', () => {
        const groups = db.groups.filter((g) => g.communityId === communityId);
        const group = groups.find((g) => g.id === input.groupId) ?? groups[0] ?? notFound('Group');
        if (db.channels.filter((x) => x.communityId === communityId).length >= 500) conflict('A community can have at most 500 channels');
        const c: Channel = { id: nextId('c'), type: input.type, name: input.name, topic: input.topic ?? '', communityId, groupId: group.id, categoryId: input.categoryId, archived: false, unreadCount: 0, mentionCount: 0 };
        db.channels.push(c);
        const cat = group.categories.find((x) => x.id === input.categoryId);
        if (!cat) c.categoryId = null;
        (cat ?? looseOf(group)).channelIds.push(c.id);
        return c;
      }),
      updateChannel: (_communityId, channelId, patch) => call('communities', () => {
        const c = db.channels.find((x) => x.id === channelId) ?? notFound('Channel');
        if (patch.name !== undefined) c.name = patch.name;
        if (patch.topic !== undefined) c.topic = patch.topic;
        if (patch.archived !== undefined) c.archived = patch.archived;
        if (patch.position !== undefined) {
          const cat = db.groups.flatMap((g) => g.categories).find((x) => x.channelIds.includes(c.id));
          if (cat) { cat.channelIds = cat.channelIds.filter((id) => id !== c.id); cat.channelIds.splice(Math.max(0, Math.min(patch.position, cat.channelIds.length)), 0, c.id); }
        }
        if (patch.categoryId !== undefined) {
          const group = groupOf(c) ?? notFound('Group');
          // Like the server: only a category of the channel's own group; none puts it with the group's loose channels.
          const target = patch.categoryId === null || patch.categoryId.endsWith('#uncategorized') ? undefined : group.categories.find((x) => x.id === patch.categoryId) ?? notFound('Category');
          for (const g of db.groups) for (const cat of g.categories) cat.channelIds = cat.channelIds.filter((id) => id !== c.id);
          (target ?? looseOf(group)).channelIds.push(c.id);
          c.categoryId = target ? target.id : null;
        }
        return c;
      }),
      deleteChannel: (_communityId, channelId) => call('communities', () => {
        db.channels = db.channels.filter((x) => x.id !== channelId);
        for (const g of db.groups) for (const cat of g.categories) cat.channelIds = cat.channelIds.filter((id) => id !== channelId);
      }),
      createCategory: (communityId, input) => call('communities', () => {
        const group = db.groups.find((g) => g.id === input.groupId) ?? db.groups.find((g) => g.communityId === communityId) ?? notFound('Group');
        if (db.groups.filter((g) => g.communityId === communityId).flatMap((g) => g.categories).filter((c) => !c.id.endsWith('#uncategorized')).length >= 200) conflict('A community can have at most 200 categories');
        const cat = { id: nextId('cat'), name: input.name, channelIds: [] };
        group.categories.push(cat);
        return cat;
      }),
      renameCategory: (_communityId, categoryId, name) => call('communities', () => {
        const cat = db.groups.flatMap((g) => g.categories).find((x) => x.id === categoryId) ?? notFound('Category');
        cat.name = name;
      }),
      moveCategory: (_communityId, categoryId, position) => call('communities', () => {
        const g = db.groups.find((x) => x.categories.some((c) => c.id === categoryId)) ?? notFound('Category');
        const cat = g.categories.find((c) => c.id === categoryId)!;
        g.categories = g.categories.filter((c) => c.id !== categoryId);
        g.categories.splice(position, 0, cat);
      }),
      deleteCategory: (_communityId, categoryId) => call('communities', () => {
        const g = db.groups.find((x) => x.categories.some((c) => c.id === categoryId)) ?? notFound('Category');
        const cat = g.categories.find((c) => c.id === categoryId)!;
        g.categories = g.categories.filter((x) => x.id !== categoryId);
        // Its channels are kept, loose in their group.
        looseOf(g).channelIds.push(...cat.channelIds);
        for (const c of db.channels) if (cat.channelIds.includes(c.id)) c.categoryId = null;
      }),
      createGroup: (communityId, input) => call('communities', () => {
        if (db.groups.filter((x) => x.communityId === communityId).length >= 50) conflict('A community can have at most 50 groups');
        const g = { id: nextId('g'), communityId, name: input.name, game: input.game, categories: [] };
        db.groups.push(g);
        return g;
      }),
      updateGroup: (_communityId, groupId, input) => call('communities', () => {
        const g = db.groups.find((x) => x.id === groupId) ?? notFound('Group');
        g.name = input.name;
        g.game = input.game;
      }),
      deleteGroup: (_communityId, groupId) => call('communities', () => {
        if (db.roles.some((r) => r.groupId === groupId)) conflict("Delete the group's roles before the group");
        db.groups = db.groups.filter((x) => x.id !== groupId);
        db.channels = db.channels.filter((c) => c.groupId !== groupId);
      }),
    },
    messaging: {
      // Newest first, like the server.
      listMessages: (cid) => call('messaging', () => ({ items: db.messages.filter((m) => m.channelId === cid).reverse(), nextCursor: null })),
      send: (cid, body, opts) => call('messaging', () => {
        if (conn !== 'online') throw new Error('Offline: message kept as draft');
        const m: Message = { id: nextId('m'), channelId: cid, authorId: d.ME_ID, body, markup: opts?.markup ?? 'markdown', createdAt: new Date().toISOString(), editedAt: null, replyToId: opts?.replyToId ?? null, threadReplyCount: 0, pinned: false, reactions: [], attachments: (opts?.attachmentIds ?? []).map((id) => uploads.get(id)?.attachment ?? notFound('Upload')), embeds: [] };
        db.messages.push(m);
        emit({ type: 'message.created', message: structuredClone(m) });
        return m;
      }),
      edit: (id, body) => call('messaging', () => patchMessage(id, (m) => { m.body = body; m.editedAt = new Date().toISOString(); })),
      remove: (id) => call('messaging', () => { db.messages = db.messages.filter((m) => m.id !== id); }),
      setReaction: (id, emoji, on) => call('messaging', () => patchMessage(id, (m) => {
        const r = m.reactions.find((x) => x.emoji === emoji);
        if (on && !r) m.reactions.push({ emoji, count: 1, byMe: true });
        else if (r && r.byMe !== on) { r.count += on ? 1 : -1; r.byMe = on; m.reactions = m.reactions.filter((x) => x.count > 0); }
      })),
      setPinned: (id, pinned) => call('messaging', () => patchMessage(id, (m) => { m.pinned = pinned; })),
      search: (cid, q) => call('messaging', () => db.messages.filter((m) => m.channelId === cid && m.body.toLowerCase().includes(q.toLowerCase())).reverse()),
      typing: () => call('messaging', () => undefined),
    },
    voiceDirectory: {
      listRooms: (cid) => call('voice', () => db.voiceRooms.filter((r) => r.channelId === cid)),
      createTemporaryRoom: (cid, name) => call('voice', () => { const r = { id: nextId('t'), channelId: cid, name, participantIds: [], limit: 6, temporary: true, requiredRole: null, prioritySpeakerIds: [] }; db.voiceRooms.push(r); return r; }),
    },
    streaming: {
      listLive: (cid) => call('streaming', () => db.streams.filter((s) => !cid || s.communityId === cid)),
      getIngest: (_cid, provider) => call('streaming', () => ({ serverUrl: provider === 'twitch' ? 'rtmp://live.twitch.tv/app' : 'rtmp://relay.opsnet.eu/live', streamKey: 'live_mock_key' })),
    },
    calendar: {
      listEvents: (range, channelId) => call('calendar', () => db.events.filter((e) => (!channelId || e.channelId === channelId) && e.occurrenceEnd > range.from && e.occurrenceStart < range.to)),
      createEvent: (target, input) => call('calendar', () => {
        if (!input.title.trim()) throw new Error('Title is required');
        const channelId = 'channelId' in target ? target.channelId : null;
        db.events.push({ ...input, id: nextId('e'), channelId, communityId: channelId ? db.channels.find((c) => c.id === channelId)?.communityId ?? null : null, hostId: d.ME_ID,
          occurrenceStart: input.start, occurrenceEnd: new Date(Date.parse(input.start) + input.durationMinutes * 60_000).toISOString(), goingCount: 0, maybeCount: 0, waitlistCount: 0, myRsvp: null, myWaitlistPosition: null });
      }),
      updateEvent: (id, patch) => call('calendar', () => {
        const e = db.events.find((x) => x.id === id) ?? notFound('Event');
        Object.assign(e, patch);
        if (patch.start) e.occurrenceStart = patch.start;
        e.occurrenceEnd = new Date(Date.parse(e.occurrenceStart) + e.durationMinutes * 60_000).toISOString();
      }),
      deleteEvent: (id) => call('calendar', () => { db.events = db.events.filter((e) => e.id !== id); }),
      setRsvp: (id, _occurrence, status) => call('calendar', () => {
        const e = db.events.find((x) => x.id === id) ?? notFound('Event');
        if (e.myRsvp === 'going') e.goingCount--;
        if (e.myRsvp === 'waitlisted') e.waitlistCount--;
        if (e.myRsvp === 'maybe') e.maybeCount--;
        const full = e.participantLimit !== null && e.goingCount >= e.participantLimit;
        e.myRsvp = status === 'going' && full ? 'waitlisted' : status;
        e.myWaitlistPosition = e.myRsvp === 'waitlisted' ? e.waitlistCount + 1 : null;
        if (e.myRsvp === 'going') e.goingCount++;
        if (e.myRsvp === 'waitlisted') e.waitlistCount++;
        if (e.myRsvp === 'maybe') e.maybeCount++;
        return { myRsvp: e.myRsvp, myWaitlistPosition: e.myWaitlistPosition };
      }),
      listRsvps: (id) => call('calendar', () => { const e = db.events.find((x) => x.id === id) ?? notFound('Event'); return { going: e.myRsvp === 'going' ? [d.ME_ID] : [], waitlist: e.myRsvp === 'waitlisted' ? [d.ME_ID] : [], maybe: e.myRsvp === 'maybe' ? [d.ME_ID] : [], declined: e.myRsvp === 'declined' ? [d.ME_ID] : [] }; }),
      listAttendance: (id, occurrence) => call('calendar', () => [...(attendance.get(`${id}@${occurrence}`) ?? [])]),
      setAttendance: (id, occurrence, userId, attended) => call('calendar', () => {
        const key = `${id}@${occurrence}`;
        const set = attendance.get(key) ?? new Set<string>();
        if (attended) set.add(userId); else set.delete(userId);
        attendance.set(key, set);
      }),
      exportIcs: (ids) => call('calendar', () => ['BEGIN:VCALENDAR', 'VERSION:2.0', 'PRODID:-//Muster//EN', ...db.events.filter((e) => ids.includes(e.id)).flatMap((e) => ['BEGIN:VEVENT', `UID:${e.id}@muster`, `SUMMARY:${e.title}`, `DTSTART:${e.start.replace(/[-:]/g, '').replace(/\.\d+/, '')}`, 'END:VEVENT']), 'END:VCALENDAR'].join('\r\n')),
      getAvailability: (channelId, from, to) => call('calendar', () => {
        const slots: Availability['slots'] = [];
        for (let t = Date.parse(from); t < Date.parse(to); t += 3_600_000) {
          const hour = new Date(t).toISOString();
          const h = new Date(t).getUTCHours();
          const base = h >= 17 && h <= 22 ? (h * 3 + new Date(t).getUTCDate()) % 9 + 2 : 0;
          const mine = availability.get(channelId)?.has(hour) ?? false;
          if (base || mine) slots.push({ hour, availableCount: base + (mine ? 1 : 0), mine });
        }
        return { memberCount: 19, slots };
      }),
      setAvailability: (channelId, hours, available) => call('calendar', () => {
        const set = availability.get(channelId) ?? new Set<string>();
        for (const h of hours) { if (available) set.add(h); else set.delete(h); }
        availability.set(channelId, set);
      }),
    },
    documents: {
      listTree: (space) => call('documents', () => db.documents.filter((x) => x.spaceId === space).sort((x, y) => x.position - y.position || x.title.toLowerCase().localeCompare(y.title.toLowerCase()))),
      getDocument: (id) => call('documents', () => db.documents.find((x) => x.id === id) ?? notFound('Document')),
      listPosts: (space) => call('documents', () => db.documents.filter((x) => x.spaceId === space && x.status === 'published').sort((x, y) => (y.publishedAt ?? '').localeCompare(x.publishedAt ?? ''))),
      createDocument: (space, input) => call('documents', () => {
        const n: DocumentNode = { id: nextId('doc'), spaceId: space, parentId: input.parentId ?? null, title: input.title, status: 'draft', revision: 1, position: bottomOf(space, input.parentId ?? null), updatedAt: new Date().toISOString(), publishedAt: null };
        db.documents.push(n); db.documentBodies[n.id] = input.markdown ?? '';
        revisions.set(n.id, [{ revision: 1, authorId: d.ME_ID, createdAt: n.updatedAt, note: '', markdown: input.markdown ?? '' }]);
        return n;
      }),
      updateDocument: (id, patch) => call('documents', () => {
        const n = db.documents.find((x) => x.id === id) ?? notFound('Document');
        // A move to another level without a position goes to its bottom, as on the server.
        const moved = patch.parentId !== undefined && patch.parentId !== n.parentId && patch.position === undefined;
        Object.assign(n, patch);
        if (moved) n.position = bottomOf(n.spaceId, n.parentId, n.id);
        return n;
      }),
      publish: (id) => call('documents', () => { const n = db.documents.find((x) => x.id === id) ?? notFound('Document'); n.status = 'published'; n.publishedAt ??= new Date().toISOString(); return n; }),
      deleteDocument: (id) => call('documents', () => {
        const gone = new Set([id]);
        for (let grew = true; grew;) { grew = false; for (const n of db.documents) if (n.parentId && gone.has(n.parentId) && !gone.has(n.id)) { gone.add(n.id); grew = true; } }
        db.documents = db.documents.filter((n) => !gone.has(n.id));
      }),
      getContent: (id) => call('documents', () => ({ id, markdown: db.documentBodies[id] ?? '', revision: db.documents.find((x) => x.id === id)?.revision ?? 1 })),
      save: (id, markdown, base, note) => call('documents', () => {
        const n = db.documents.find((x) => x.id === id) ?? notFound('Document');
        const history = historyOf(id);
        if (base !== n.revision) staleRevision();
        db.documentBodies[id] = markdown; n.revision += 1; n.updatedAt = new Date().toISOString();
        history.unshift({ revision: n.revision, authorId: d.ME_ID, createdAt: n.updatedAt, note: note ?? '', markdown });
        return { id, markdown, revision: n.revision };
      }),
      listRevisions: (id) => call('documents', () => historyOf(id).map(({ markdown: _m, ...r }) => r)),
      getRevision: (id, revision) => call('documents', () => historyOf(id).find((r) => r.revision === revision) ?? notFound('Revision')),
      restoreRevision: (id, revision) => call('documents', () => {
        const n = db.documents.find((x) => x.id === id) ?? notFound('Document');
        const history = historyOf(id);
        const old = history.find((r) => r.revision === revision) ?? notFound('Revision');
        db.documentBodies[id] = old.markdown; n.revision += 1; n.updatedAt = new Date().toISOString();
        history.unshift({ revision: n.revision, authorId: d.ME_ID, createdAt: n.updatedAt, note: `Restored revision ${revision}`, markdown: old.markdown });
        return { id, markdown: old.markdown, revision: n.revision };
      }),
      listComments: (id) => call('documents', () => docComments.filter((c) => c.docId === id).map(plainComment)),
      addComment: (id, anchor, body) => call('documents', () => {
        const c = { docId: id, id: nextId('dc'), authorId: d.ME_ID, anchor, body, createdAt: new Date().toISOString() };
        docComments.push(c);
        return plainComment(c);
      }),
      editComment: (id, body) => call('documents', () => { const c = docComments.find((x) => x.id === id) ?? notFound('Comment'); c.body = body; return plainComment(c); }),
      deleteComment: (id) => call('documents', () => { const i = docComments.findIndex((x) => x.id === id); if (i >= 0) docComments.splice(i, 1); }),
    },
    pages: {
      getPage: (channelId) => call('pages', () => {
        const type = db.channels.find((c) => c.id === channelId)?.type;
        const markdown = db.documentBodies[channelId] ?? '';
        return { channelId, markdown, revision: pageRevision(channelId), updatedAt: markdown ? new Date().toISOString() : null, ...(type === 'rules' ? { acceptedRevision: rulesAccepted.get(channelId) ?? null } : {}) };
      }),
      savePage: (channelId, markdown, base) => call('pages', () => {
        if (base !== pageRevision(channelId)) staleRevision();
        db.documentBodies[channelId] = markdown;
        pageRevisions.set(channelId, base + 1);
        return { channelId, markdown, revision: base + 1, updatedAt: new Date().toISOString() };
      }),
      acceptRules: (channelId, revision) => call('pages', () => { rulesAccepted.set(channelId, revision); }),
      listAcceptances: () => call('pages', () => []),
    },
    collaboration: {
      listThreads: (cid) => call('collaboration', () => db.threads.filter((t) => t.channelId === cid)),
      getForumSummaries: (communityId) => call('collaboration', () => ({
        forums: db.channels.filter((c) => c.type === 'forum' && c.communityId === communityId).map((c) => {
          const threads = db.threads.filter((t) => t.channelId === c.id).sort((a, b) => b.lastActivityAt.localeCompare(a.lastActivityAt));
          const latest = threads[0];
          return { channelId: c.id, archived: c.archived, threadCount: threads.length, postCount: threads.reduce((n, t) => n + 1 + t.replyCount, 0), lastActivityAt: latest?.lastActivityAt ?? null,
            latestThread: latest ? { id: latest.id, title: latest.title, authorId: latest.authorId, lastActivityAt: latest.lastActivityAt } : null,
            unread: threads.some((t) => firstUnread(t.id) !== null) };
        }),
        newestMemberId: null,
      })),
      listTopics: (cid, page, tag) => call('collaboration', () => {
        const forum = db.threads.filter((t) => t.channelId === cid);
        const tags = [...new Set(forum.flatMap((t) => t.tags))].sort();
        const all = forum.filter((t) => !tag || t.tags.includes(tag))
          .sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.lastActivityAt.localeCompare(a.lastActivityAt));
        const items = all.slice((page - 1) * TOPICS_PER_PAGE, page * TOPICS_PER_PAGE).map((t) => {
          const posts = postsOf(t.id);
          const replies = posts.slice(1);
          const repliers = [...new Set(replies.toReversed().flatMap((p) => (p.authorId ? [p.authorId] : [])))];
          const first = firstUnread(t.id);
          return { ...t, preview: (posts[0]?.body.split('\n').find((l) => l.trim()) ?? '').replace(/^[#>*+\-\s]+/, '').slice(0, 140),
            lastPostNumber: posts.at(-1)?.number ?? 0, lastPosterId: posts.at(-1)?.authorId ?? null, recentRepliers: repliers.slice(0, 3),
            replierCount: repliers.length, unread: first !== null, firstUnreadNumber: first };
        });
        return { items, tags, page, pageCount: Math.ceil(all.length / TOPICS_PER_PAGE), total: all.length };
      }),
      getTopicPage: (tid, page) => call('collaboration', () => {
        const thread = db.threads.find((t) => t.id === tid) ?? notFound('Thread');
        const all = postsOf(tid);
        const posts = all.slice((page - 1) * POSTS_PER_PAGE, page * POSTS_PER_PAGE);
        const authors = Object.fromEntries([...new Set(posts.flatMap((p) => (p.authorId ? [p.authorId] : [])))].map((id) => [id, {
          postCount: db.forumPosts.filter((p) => p.authorId === id).length, joinedAt: '2026-01-15T00:00:00Z',
        }]));
        return { thread, posts, authors, page, pageCount: Math.ceil(all.length / POSTS_PER_PAGE), total: all.length };
      }),
      markTopicRead: (tid, number) => call('collaboration', () => {
        const last = postsOf(tid).at(-1)?.number ?? 0;
        forumReads.set(tid, Math.max(forumReads.get(tid) ?? 0, Math.min(number, last)));
      }),
      markForumAreaRead: (communityId, groupId) => call('collaboration', () => {
        const base = groupId === null || groupId.endsWith('#community');
        const forums = db.channels.filter((c) => c.type === 'forum' && c.communityId === communityId && (base ? !c.groupId : c.groupId === groupId));
        for (const t of db.threads.filter((t) => forums.some((c) => c.id === t.channelId))) forumReads.set(t.id, postsOf(t.id).at(-1)?.number ?? 0);
      }),
      locatePost: (postId) => call('collaboration', () => {
        const post = db.forumPosts.find((p) => p.id === postId) ?? notFound('Post');
        const thread = db.threads.find((t) => t.id === post.threadId) ?? notFound('Thread');
        const index = postsOf(thread.id).indexOf(post);
        return { threadId: thread.id, channelId: thread.channelId, postNumber: post.number, page: Math.floor(index / POSTS_PER_PAGE) + 1 };
      }),
      getThread: (tid) => call('collaboration', () => ({ thread: db.threads.find((t) => t.id === tid) ?? notFound('Thread'), posts: postsOf(tid) })),
      reply: (tid, body, opts) => call('collaboration', () => {
        const t = db.threads.find((x) => x.id === tid) ?? notFound('Thread');
        if (t.locked) throw new Error('This thread is locked');
        if (!body.trim()) throw new Error('Reply is empty');
        const p = { id: nextId('fp'), threadId: tid, number: nextNumber(tid), authorId: d.ME_ID, body, markup: opts?.markup ?? 'markdown' as const, createdAt: new Date().toISOString(), editedAt: null, replyToId: opts?.replyToId ?? null };
        db.forumPosts.push(p); t.replyCount++; t.lastActivityAt = p.createdAt;
        forumReads.set(tid, Math.max(forumReads.get(tid) ?? 0, p.number));
        return p;
      }),
      createThread: (cid, input) => call('collaboration', () => {
        if (!input.title.trim()) throw new Error('Title is required');
        const now = new Date().toISOString();
        const t = { id: nextId('f'), channelId: cid, title: input.title.trim(), tags: input.tags, authorId: d.ME_ID, replyCount: 0, lastActivityAt: now, pinned: false, locked: false };
        db.threads.push(t);
        db.forumPosts.push({ id: nextId('fp'), threadId: t.id, number: 1, authorId: d.ME_ID, body: input.body, markup: 'markdown', createdAt: now, editedAt: null, replyToId: null });
        forumReads.set(t.id, 1);
        return t;
      }),
      updateThread: (tid, patch) => call('collaboration', () => Object.assign(db.threads.find((t) => t.id === tid) ?? notFound('Thread'), patch)),
      deleteThread: (tid) => call('collaboration', () => { db.threads = db.threads.filter((t) => t.id !== tid); db.forumPosts = db.forumPosts.filter((p) => p.threadId !== tid); }),
      listTasks: (cid) => call('collaboration', () => db.tasks.filter((t) => cid === null ? t.assigneeId === d.ME_ID || (t.channelId === null && t.creatorId === d.ME_ID) : t.channelId === cid)),
      createTask: (cid, input) => call('collaboration', () => {
        // As server/src/tasks.rs: a one-line title of 1–200 characters; a personal task is mine or nobody's.
        const title = input.title.trim();
        if (!title || title.length > 200 || /[\u0000-\u001f\u007f]/.test(title)) invalid({ title: '1 to 200 characters on one line, without control characters' });
        if (input.priority && !['high', 'medium', 'low'].includes(input.priority)) invalid({ priority: 'high, medium or low' });
        if (cid === null && input.assigneeId && input.assigneeId !== d.ME_ID) invalid({ assigneeId: "Personal tasks are yours or nobody's" });
        const t: TaskItem = { id: nextId('task'), channelId: cid, creatorId: d.ME_ID, title, assigneeId: input.assigneeId ?? (cid === null ? d.ME_ID : null), due: input.due ?? null, priority: input.priority ?? 'medium', done: false };
        db.tasks.push(t);
        return t;
      }),
      updateTask: (id, patch) => call('collaboration', () => Object.assign(db.tasks.find((t) => t.id === id) ?? notFound('Task'), patch)),
      deleteTask: (id) => call('collaboration', () => { db.tasks = db.tasks.filter((t) => t.id !== id); }),
      listPolls: (cid) => call('collaboration', () => db.polls.filter((p) => p.channelId === cid)),
      createPoll: (cid, input) => call('collaboration', () => {
        const p: Poll = { id: nextId('poll'), channelId: cid, authorId: d.ME_ID, question: input.question, options: input.options.map((label) => ({ label, votes: 0 })), totalVotes: 0, myVote: null, closesAt: input.closesAt ?? null, closed: false };
        db.polls.unshift(p);
        return p;
      }),
      vote: (id, i) => call('collaboration', () => {
        const p = db.polls.find((x) => x.id === id) ?? notFound('Poll');
        // As server/src/polls.rs: 409 once closed; an option must index the poll's options.
        if (p.closed) conflict('The poll is closed');
        if (i !== null && !(Number.isInteger(i) && i >= 0 && i < p.options.length)) invalid({ option: "An index into the poll's options" });
        // Counts include my vote, as on the server.
        if (p.myVote !== null) { p.options[p.myVote]!.votes--; p.totalVotes--; }
        if (i !== null) { p.options[i]!.votes++; p.totalVotes++; }
        p.myVote = i;
        return p;
      }),
      closePoll: (id) => call('collaboration', () => Object.assign(db.polls.find((x) => x.id === id) ?? notFound('Poll'), { closed: true })),
      deletePoll: (id) => call('collaboration', () => { db.polls = db.polls.filter((x) => x.id !== id); }),
      getForm: (cid) => call('collaboration', () => db.forms.find((f) => f.channelId === cid) ?? null),
      saveForm: (cid, input) => call('collaboration', () => {
        const existing = db.forms.find((f) => f.channelId === cid);
        if (existing) return Object.assign(existing, input);
        const f: FormDefinition = { id: cid, channelId: cid, kind: db.channels.find((c) => c.id === cid)?.type === 'application' ? 'application' : 'form', myResponse: null, myStatus: null, responseCount: 0, ...input };
        db.forms.push(f);
        return f;
      }),
      submitForm: (cid, answers) => call('collaboration', () => {
        const f = db.forms.find((x) => x.channelId === cid) ?? notFound('Form');
        for (const field of f.fields) { const v = answers[field.id]?.trim() ?? ''; if (field.required && !v) throw new Error(`${field.label} is required`); if (field.minLength && v.length < field.minLength) throw new Error(`${field.label} needs at least ${field.minLength} characters`); }
        if (!f.myResponse) f.responseCount++;
        f.myResponse = answers; f.myStatus = f.kind === 'application' ? 'pending' : 'submitted';
        const list = responses.get(cid) ?? [];
        const mine: FormResponse = { id: `resp-${cid}`, channelId: cid, userId: d.ME_ID, fields: f.fields, answers, status: f.myStatus, reviewerId: null, createdAt: new Date().toISOString() };
        responses.set(cid, [...list.filter((r) => r.userId !== d.ME_ID), mine]);
        return f;
      }),
      // As server/src/forms.rs: every response, oldest first, to whoever manages the channel (owners in the mock).
      listResponses: (cid) => call('collaboration', () => {
        if (!managesChannel(cid)) forbidden();
        return responses.get(cid) ?? [];
      }),
      decideResponse: (rid, decision) => call('collaboration', () => {
        const r = [...responses.values()].flat().find((x) => x.id === rid) ?? notFound('Response');
        if (!managesChannel(r.channelId)) forbidden();
        if (r.status !== 'pending') conflict('Only pending applications can be decided');
        r.status = decision === 'approve' ? 'approved' : 'denied';
        r.reviewerId = d.ME_ID;
        const f = db.forms.find((x) => x.channelId === r.channelId);
        if (f && r.userId === d.ME_ID) f.myStatus = r.status;
      }),
    },
    discovery: {
      listIndexers: () => call('discovery', () => db.indexers),
      addIndexer: (host) => call('discovery', () => { const h = hostOf(host); if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(h)) throw new Error(`“${host}” is not a valid hostname`); const ix = { id: nextId('ix'), host: h, name: 'Custom indexer', enabled: true }; db.indexers.push(ix); return ix; }),
      setIndexerEnabled: (id, enabled) => call('discovery', () => { const ix = db.indexers.find((i) => i.id === id); if (ix) ix.enabled = enabled; }),
      removeIndexer: (id) => call('discovery', () => { db.indexers = db.indexers.filter((i) => i.id !== id); }),
      search: (q) => call('discovery', () => {
        const on = new Set(db.indexers.filter((i) => i.enabled).map((i) => i.host));
        const text = q.text?.toLowerCase() ?? '';
        const game = q.game?.toLowerCase();
        return db.listings.filter((l) => on.has(l.indexer)
          && (!text || [l.name, l.description].join(' ').toLowerCase().includes(text))
          && (!game || l.games.some((g) => g.toLowerCase() === game)) && (!q.language || l.language === q.language || l.language.startsWith(`${q.language}-`))
          && (!q.registration || l.registration === q.registration) && (!q.recruitingOnly || l.recruiting));
      }),
      probe: (input) => call('discovery', () => {
        const host = hostOf(input);
        if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(host)) return { kind: 'invalid' as const, input };
        const known = db.instances.find((i) => i.host === host);
        const l = db.listings.find((x) => x.host === host);
        const version = known?.version ?? l?.serverVersion;
        if (!version || l?.status === 'offline') return { kind: 'unreachable' as const, host };
        if (!isCompatible(version)) return { kind: 'incompatible' as const, host, version };
        return { kind: 'ok' as const, host, name: known?.name ?? l?.name ?? host, version, registration: db.capabilities[known?.id ?? '']?.registration ?? l?.registration ?? 'open' };
      }),
    },
    servers: {
      list: () => call('servers', () => db.instances.toSorted((a, b) => Number(b.favorite) - Number(a.favorite))),
      remember: (host) => call('servers', () => {
        const h = hostOf(host);
        const existing = db.instances.find((i) => i.host === h);
        if (existing) return existing;
        const l = db.listings.find((x) => x.host === h);
        const inst = { id: h, host: h, name: l?.name ?? h, region: l?.region ?? '', version: l?.serverVersion ?? '0.9.0', latencyMs: l?.latencyMs ?? null, communityCount: 0, userCount: l?.memberCount ?? 0, trustedByUser: false, favorite: false };
        db.instances.push(inst); serverState[inst.id] = 'signed-out';
        return inst;
      }),
      forget: (id) => call('servers', () => { db.instances = db.instances.filter((i) => i.id !== id); accounts.delete(id); }),
      state: (id) => serverState[id] ?? 'disconnected',
      subscribe: (cb) => { serverSubs.add(cb); return () => { serverSubs.delete(cb); }; },
      connect: async (id) => {
        const inst = db.instances.find((i) => i.id === id);
        if (!inst) return setServerState(id, 'unavailable');
        if (!isCompatible(inst.version)) return setServerState(id, 'incompatible');
        setServerState(id, 'connecting');
        await latency();
        return setServerState(id, accounts.has(id) ? 'authenticated' : 'signed-out');
      },
      disconnect: (id) => call('servers', () => { setServerState(id, 'disconnected'); }),
      capabilities: (id) => call('servers', () => db.capabilities[id] ?? notFound(`Capabilities for ${id}`)),
      setTrusted: (id, trusted) => call('servers', () => { const i = db.instances.find((x) => x.id === id); if (i) i.trustedByUser = trusted; }),
      setFavorite: (id, favorite) => call('servers', () => { const i = db.instances.find((x) => x.id === id); if (i) i.favorite = favorite; }),
      testConnection: () => call('servers', () => ({ uploadKbps: 20000, rttMs: 40, testedAt: new Date().toISOString() })),
    },
    accounts: {
      signIn: (id, input) => call('accounts', (): SignInResult => {
        if (input.password === 'wrong') return { kind: 'error', problem: { code: 'invalid_credentials', message: 'Invalid username or password', status: 401 } };
        if (input.username === 'pending') { setServerState(id, 'pending-approval'); return { kind: 'pending' }; }
        if (id === 'milsim' && !input.twoFactorCode) return { kind: 'two-factor' };
        if (input.twoFactorCode === '000000') return { kind: 'error', problem: { code: 'invalid_second_factor', message: 'Invalid two-factor code', status: 401 } };
        const account = mockAccount(id, input.username, input.username, !!input.twoFactorCode);
        accounts.set(id, account); setServerState(id, 'authenticated');
        return { kind: 'ok', account };
      }),
      register: (id, input) => call('accounts', (): RegisterResult => {
        if (passwordLength(input.password) < PASSWORD_MIN) return { kind: 'error', problem: { code: 'validation_failed', message: 'One or more fields are invalid', status: 400, fields: { password: 'Must be at least 15 characters' } } };
        if (db.capabilities[id]?.registration === 'closed') return { kind: 'error', problem: { code: 'registration_closed', message: 'This server does not accept new registrations', status: 403 } };
        if (db.capabilities[id]?.registration === 'application' && !input.inviteCode) { setServerState(id, 'pending-approval'); return { kind: 'pending' }; }
        const account = mockAccount(id, input.username, input.displayName, false);
        accounts.set(id, account); setServerState(id, 'authenticated');
        return { kind: 'ok', account };
      }),
      signOut: (id) => call('accounts', () => { accounts.delete(id); setServerState(id, 'signed-out'); }),
      account: (id) => call('accounts', () => accounts.get(id) ?? null),
      listSessions: () => call('accounts', (): AccountSession[] => [
        { id: 's1', device: 'Chrome on Windows', platform: 'windows', userAgent: 'Mozilla/5.0 (Windows NT 10.0) Chrome/140.0', address: '203.0.•••.•••', createdAt: new Date(Date.now() - 2 * 864e5).toISOString(), lastUsedAt: new Date().toISOString(), expiresAt: new Date(Date.now() + 5 * 864e5).toISOString(), current: true },
        { id: 's2', device: 'Firefox on Linux', platform: 'linux', userAgent: 'Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0', address: '2001:db8:••••:••••', createdAt: new Date(Date.now() - 4 * 864e5).toISOString(), lastUsedAt: new Date(Date.now() - 3 * 864e5).toISOString(), expiresAt: new Date(Date.now() + 3 * 864e5).toISOString(), current: false },
      ]),
      revokeSession: () => call('accounts', () => undefined),
      revokeOtherSessions: () => call('accounts', () => undefined),
      directMessages: () => call('accounts', () => ({ acceptNew: acceptNewDirect })),
      setDirectMessages: (_serverId, on) => call('accounts', () => { acceptNewDirect = on; }),
    },
    steam: {
      state: () => call('steam', () => steam),
      connect: () => call('steam', () => { steam = 'connected'; return steam; }),
      disconnect: () => call('steam', () => { steam = 'disconnected'; }),
      friends: () => call('steam', () => (steam === 'connected' ? [
        { steamId: '1', name: 'ferro_hauls', status: 'in-game' as const, game: 'Star Citizen', joinable: true },
        { steamId: '2', name: 'tarn.exe', status: 'in-game' as const, game: 'Arma Reforger', joinable: true },
        { steamId: '3', name: 'pixelwitch', status: 'online' as const, game: null, joinable: false },
        { steamId: '4', name: 'moth_light', status: 'offline' as const, game: null, joinable: false },
      ] : [])),
      joinGame: () => call('steam', () => undefined),
      invite: () => call('steam', () => undefined),
    },
    administration: {
      listRoles: (cid) => call('admin', () => db.roles.filter((r) => r.communityId === cid).sort((a, b) => b.position - a.position)),
      listPermissions: () => call('admin', () => PERMISSIONS),
      createRole: (cid, input) => call('admin', () => addRole(cid, { name: roleName(input.name), color: input.color, permissions: input.permissions, groupId: input.groupId ?? null })),
      cloneRole: (cid, id) => call('admin', () => {
        const source = db.roles.find((r) => r.communityId === cid && r.id === id) ?? notFound('Role');
        return addRole(cid, { name: roleName(`${source.name.slice(0, 35).trimEnd()} copy`), color: source.color, permissions: [...source.permissions], groupId: source.groupId });
      }),
      updateRole: (cid, id, input) => call('admin', () => {
        const mine = db.roles.filter((r) => r.communityId === cid);
        const role = mine.find((r) => r.id === id) ?? notFound('Role');
        const name = roleName(input.name);
        const highest = Math.max(...mine.map((r) => r.position));
        if (role.isDefault ? input.position !== 0 : input.position < 1 || input.position > highest) invalid({ position: 'Must be between 1 and the highest role position' });
        // As the server: the roles in between shift by one.
        for (const r of mine) {
          if (r === role) continue;
          if (input.position > role.position && r.position > role.position && r.position <= input.position) r.position -= 1;
          if (input.position < role.position && r.position >= input.position && r.position < role.position) r.position += 1;
        }
        Object.assign(role, { name, color: /^#[0-9a-f]{6}$/i.test(input.color) ? input.color : role.color, permissions: [...input.permissions], position: input.position });
        return role;
      }),
      deleteRole: (cid, id) => call('admin', () => { db.roles = db.roles.filter((r) => !(r.communityId === cid && r.id === id)); }),
      listApplications: (cid) => call('admin', () => db.applications.filter((a) => a.communityId === cid)),
      decideApplication: (id, decision) => call('admin', () => { const a = db.applications.find((x) => x.id === id) ?? notFound('Application'); a.status = decision; }),
      moderationLog: () => call('admin', () => db.modLog),
      kick: () => call('admin', () => undefined),
      ban: () => call('admin', () => undefined),
      unban: () => call('admin', () => undefined),
      archiveChannel: (_communityId, id, archived) => call('admin', () => { const c = db.channels.find((x) => x.id === id); if (c) c.archived = archived; }),
      importDiscordTemplate: (_communityId, url) => call('admin', () => { if (!/discord\.new\/\w+/.test(url)) throw new Error('Not a discord.new template link'); return { categories: 4, channels: 17, roles: 6 }; }),
    },
    files: {
      upload: (_cid, file) => call('files', () => {
        const kind: Attachment['kind'] = file.type.startsWith('image/') ? 'image' : file.type.startsWith('video/') ? 'video' : 'file';
        const attachment: Attachment = { id: nextId('f'), name: file.name, sizeBytes: file.size, kind, url: '' };
        uploads.set(attachment.id, { attachment, blob: file });
        return attachment;
      }),
      download: (id) => call('files', () => uploads.get(id)?.blob ?? new Blob([placeholderSvg('file')], { type: 'image/svg+xml' })),
      storage: () => call('files', () => ({ usedBytes: [...uploads.values()].reduce((n, u) => n + u.blob.size, 0), quotaBytes: 5 * 1024 ** 3, maxUploadBytes: 25 * 1024 ** 2 })),
      listMedia: (cid, kind) => call('files', () => db.messages.filter((m) => m.channelId === cid).flatMap((m) => m.attachments
        .filter((a) => a.kind !== 'file' && (!kind || a.kind === kind))
        .map((a) => ({ ...a, messageId: m.id, authorId: m.authorId, createdAt: m.createdAt }))).reverse()),
      listEmotes: (communityId) => call('files', () => emotes.filter((e) => e.communityId === communityId || e.communityId === '*').map((e) => ({ ...e, communityId }))),
      emoteImage: (id) => call('files', () => emoteBlobs.get(id) ?? new Blob([placeholderSvg(emotes.find((e) => e.id === id)?.name ?? '?')], { type: 'image/svg+xml' })),
      addEmote: (communityId, name, image) => call('files', () => {
        if (emotes.some((e) => e.name.toLowerCase() === name.toLowerCase())) throw new Error('An emote with this name already exists.');
        const e: Emote = { id: nextId('e'), communityId, name, animated: image.type === 'image/gif' };
        emotes.push(e); emoteBlobs.set(e.id, image);
        return e;
      }),
      renameEmote: (id, name) => call('files', () => Object.assign(emotes.find((e) => e.id === id) ?? notFound('Emote'), { name })),
      deleteEmote: (id) => call('files', () => { emotes = emotes.filter((e) => e.id !== id); }),
      iconImage: (id) => call('files', () => iconBlobs.get(id) ?? notFound('Icon')),
      setIcon: (target, image) => call('files', () => {
        const owner = iconOwner(target);
        const id = nextId('i');
        iconBlobs.set(id, image);
        owner.iconId = id;
        return id;
      }),
      removeIcon: (target) => call('files', () => {
        const owner = iconOwner(target);
        if (!owner.iconId) notFound('Icon');
        owner.iconId = null;
      }),
    },
    notifications: {
      list: () => call('notifications', () => db.notifications),
      markRead: (ids, read) => call('notifications', () => { db.notifications.forEach((n) => { if (ids.includes(n.id)) n.read = read; }); }),
      snooze: (id, until) => call('notifications', () => { const n = db.notifications.find((x) => x.id === id); if (n) n.snoozedUntil = until; }),
    },
    realtime: {
      subscribe(l) { listeners.add(l); return () => listeners.delete(l); },
      state: () => conn,
    },
  };
}
