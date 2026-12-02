import type { Services, RealtimeEvent, ConnectionState, ServerAccount, SteamState } from '@/services/types';
import type { AvailabilitySlot, CalendarEvent, Message } from '@/types/models';
import { isCompatible, type ServerConnectionState } from '@/types/capabilities';
import * as d from './data';
import * as srv from './serverData';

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
let seq = 1000;
const nextId = (p: string) => `${p}${++seq}`;

export function createMockServices(): Services {
  const db = structuredClone({ ...d, ...srv });
  const serverState: Record<string, ServerConnectionState> = { ...srv.initialConnectionState };
  const serverSubs = new Set<(id: string, st: ServerConnectionState) => void>();
  const setServerState = (id: string, st: ServerConnectionState) => { serverState[id] = st; serverSubs.forEach((f) => f(id, st)); return st; };
  const accounts = new Map<string, ServerAccount>(['opsnet', 'frontier', 'home'].map((id) => [id, { serverId: id, displayName: 'Kestrel', username: 'kestrel', email: id === 'home' ? null : 'kestrel@example.org', twoFactor: id === 'opsnet' }]));
  let steam: SteamState = 'disconnected';
  const hostOf = (input: string) => input.trim().replace(/^https?:\/\//, '').split('/')[0]?.toLowerCase() ?? '';
  const availability = new Map<string, AvailabilitySlot>();
  const listeners = new Set<(e: RealtimeEvent) => void>();
  let conn: ConnectionState = 'online';
  const emit = (e: RealtimeEvent) => listeners.forEach((l) => l(e));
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
      listInstances: () => call('communities', () => db.instances),
      listMyCommunities: () => call('communities', () => db.communities),
      getGroups: (cid) => call('communities', () => db.groups.filter((g) => g.communityId === cid)),
      getChannels: (cid) => call('communities', () => db.channels.filter((c) => c.communityId === cid)),
      getChannel: (id) => call('communities', () => db.channels.find((c) => c.id === id) ?? notFound('Channel')),
      listDirectChannels: () => call('communities', () => db.channels.filter((c) => c.communityId === null)),
      markRead: (id) => call('communities', () => { const c = db.channels.find((x) => x.id === id); if (c) { c.unreadCount = 0; c.mentionCount = 0; } }),
    },
    messaging: {
      listMessages: (cid) => call('messaging', () => ({ items: db.messages.filter((m) => m.channelId === cid), nextCursor: null })),
      send: (cid, body, opts) => call('messaging', () => {
        if (conn !== 'online') throw new Error('Offline: message kept as draft');
        const m: Message = { id: nextId('m'), channelId: cid, authorId: d.ME_ID, body, markup: opts?.markup ?? 'markdown', createdAt: new Date().toISOString(), editedAt: null, replyToId: opts?.replyToId ?? null, threadReplyCount: 0, pinned: false, reactions: [], attachments: [], embeds: [] };
        db.messages.push(m);
        emit({ type: 'message.created', message: structuredClone(m) });
        return m;
      }),
      edit: (id, body) => call('messaging', () => patchMessage(id, (m) => { m.body = body; m.editedAt = new Date().toISOString(); })),
      remove: (id) => call('messaging', () => { db.messages = db.messages.filter((m) => m.id !== id); }),
      toggleReaction: (id, emoji) => call('messaging', () => patchMessage(id, (m) => {
        const r = m.reactions.find((x) => x.emoji === emoji);
        if (!r) m.reactions.push({ emoji, count: 1, byMe: true });
        else { r.count += r.byMe ? -1 : 1; r.byMe = !r.byMe; m.reactions = m.reactions.filter((x) => x.count > 0); }
      })),
      setPinned: (id, pinned) => call('messaging', () => patchMessage(id, (m) => { m.pinned = pinned; })),
      search: (cid, q) => call('messaging', () => db.messages.filter((m) => m.channelId === cid && m.body.toLowerCase().includes(q.toLowerCase()))),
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
      listEvents: () => call('calendar', () => db.events),
      setRsvp: (id, rsvp) => call('calendar', () => { const e = db.events.find((x) => x.id === id) ?? notFound('Event'); if (e.myRsvp === 'going') e.goingCount--; if (rsvp === 'going') e.goingCount++; e.myRsvp = rsvp; return e; }),
      createEvent: (input) => call('calendar', () => {
        if (!input.title.trim()) throw new Error('Title is required');
        if (input.durationMinutes <= 0) throw new Error('Duration must be longer than zero');
        const e = { ...input, id: nextId('e'), goingCount: 1, maybeCount: 0, myRsvp: 'going' as const }; db.events.push(e); return e;
      }),
      getAvailability: (groupId, weekStart) => call('calendar', () => {
        const out: AvailabilitySlot[] = [];
        ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'].forEach((day, di) => { for (let hour = 17; hour < 24; hour++) {
          const key = `${groupId}:${weekStart}:${day}:${hour}`;
          out.push(availability.get(key) ?? { day, hour, availableCount: (di * 7 + hour * 3) % 12 + (hour >= 19 && hour <= 21 ? 5 : 0), memberCount: 19, mine: false });
        } });
        return out;
      }),
      toggleMyAvailability: (groupId, day, hour) => call('calendar', () => {
        const key = `${groupId}:week:${day}:${hour}`;
        const cur = availability.get(key) ?? { day, hour, availableCount: 6, memberCount: 19, mine: false };
        const next = { ...cur, mine: !cur.mine, availableCount: cur.availableCount + (cur.mine ? -1 : 1) };
        availability.set(key, next);
        return next;
      }),
      updateEvent: (id, patch) => call('calendar', () => Object.assign(db.events.find((x) => x.id === id) ?? notFound('Event'), patch) as CalendarEvent),
      deleteEvent: (id) => call('calendar', () => { db.events = db.events.filter((e) => e.id !== id); }),
      exportIcs: (ids) => call('calendar', () => ['BEGIN:VCALENDAR', 'VERSION:2.0', 'PRODID:-//Muster//EN', ...db.events.filter((e) => ids.includes(e.id)).flatMap((e) => ['BEGIN:VEVENT', `UID:${e.id}@muster`, `DTSTART:${e.start.replace(/[-:]/g, '').slice(0, 15)}Z`, `SUMMARY:${e.title}`, e.recurrence !== 'none' ? `RRULE:FREQ=${e.recurrence.toUpperCase()}` : '', 'END:VEVENT'].filter(Boolean)), 'END:VCALENDAR'].join('\r\n')),
    },
    documents: {
      listTree: (space) => call('documents', () => db.documents.filter((x) => !space || x.spaceId === space)),
      getContent: (id) => call('documents', () => ({ id, markdown: db.documentBodies[id] ?? '', revision: 14 })),
      save: (id, markdown, base) => call('documents', () => { db.documentBodies[id] = markdown; return { id, markdown, revision: base + 1 }; }),
      publish: (id) => call('documents', () => { const n = db.documents.find((x) => x.id === id) ?? notFound('Document'); n.status = 'published'; return n; }),
      listRevisions: () => call('documents', () => [14, 13, 12].map((revision, i) => ({ revision, authorId: ['juno', 'rook', 'juno'][i] ?? 'juno', createdAt: new Date(Date.now() - i * 864e5 * 4).toISOString(), note: ['Added broadcast rules', 'Clarified PTT timing', 'Table of nets'][i] ?? '' }))),
      restoreRevision: (id, revision) => call('documents', () => ({ id, markdown: db.documentBodies[id] ?? '', revision: revision + 100 })),
      listComments: () => call('documents', () => [{ id: 'dc1', authorId: 'rook', anchor: 'Whispers and broadcasts', body: 'Should we mention the Commander can mute a net?', createdAt: new Date().toISOString() }]),
      addComment: (_id, anchor, body) => call('documents', () => ({ id: nextId('dc'), authorId: d.ME_ID, anchor, body, createdAt: new Date().toISOString() })),
    },
    collaboration: {
      listThreads: (cid) => call('collaboration', () => db.threads.filter((t) => t.channelId === cid)),
      getThread: (tid) => call('collaboration', () => ({ thread: db.threads.find((t) => t.id === tid) ?? notFound('Thread'), posts: db.forumPosts.filter((p) => p.threadId === tid) })),
      reply: (tid, body, opts) => call('collaboration', () => {
        const t = db.threads.find((x) => x.id === tid) ?? notFound('Thread');
        if (t.locked) throw new Error('This thread is locked');
        if (!body.trim()) throw new Error('Reply is empty');
        const p = { id: nextId('fp'), threadId: tid, authorId: d.ME_ID, body, markup: opts?.markup ?? 'markdown' as const, createdAt: new Date().toISOString(), editedAt: null, replyToId: opts?.replyToId ?? null };
        db.forumPosts.push(p); t.replyCount++; t.lastActivityAt = p.createdAt;
        return p;
      }),
      createThread: (cid, input) => call('collaboration', () => {
        if (!input.title.trim()) throw new Error('Title is required');
        const now = new Date().toISOString();
        const t = { id: nextId('f'), channelId: cid, title: input.title.trim(), tags: input.tags, authorId: d.ME_ID, replyCount: 0, lastActivityAt: now, pinned: false, locked: false };
        db.threads.push(t);
        db.forumPosts.push({ id: nextId('fp'), threadId: t.id, authorId: d.ME_ID, body: input.body, markup: 'markdown', createdAt: now, editedAt: null, replyToId: null });
        return t;
      }),
      listTasks: (cid) => call('collaboration', () => db.tasks.filter((t) => cid === null ? t.assigneeId === d.ME_ID : t.channelId === cid)),
      updateTask: (id, patch) => call('collaboration', () => Object.assign(db.tasks.find((t) => t.id === id) ?? notFound('Task'), patch)),
      listPolls: (cid) => call('collaboration', () => db.polls.filter((p) => p.channelId === cid)),
      vote: (id, i) => call('collaboration', () => { const p = db.polls.find((x) => x.id === id) ?? notFound('Poll'); p.myVote = i; return p; }),
      getForm: (cid) => call('collaboration', () => db.forms.find((f) => f.channelId === cid) ?? notFound('Form')),
      submitForm: (id, answers) => call('collaboration', () => { const f = db.forms.find((x) => x.id === id) ?? notFound('Form'); for (const field of f.fields) { const v = answers[field.id]?.trim() ?? ''; if (field.required && !v) throw new Error(`${field.label} is required`); if (field.minLength && v.length < field.minLength) throw new Error(`${field.label} needs at least ${field.minLength} characters`); } f.myResponse = answers; f.responseCount++; return f; }),
    },
    discovery: {
      listIndexers: () => call('discovery', () => db.indexers),
      addIndexer: (host) => call('discovery', () => { const h = hostOf(host); if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(h)) throw new Error(`“${host}” is not a valid hostname`); const ix = { id: nextId('ix'), host: h, name: 'Custom indexer', enabled: true }; db.indexers.push(ix); return ix; }),
      setIndexerEnabled: (id, enabled) => call('discovery', () => { const ix = db.indexers.find((i) => i.id === id); if (ix) ix.enabled = enabled; }),
      removeIndexer: (id) => call('discovery', () => { db.indexers = db.indexers.filter((i) => i.id !== id); }),
      search: (q) => call('discovery', () => {
        const on = new Set(db.indexers.filter((i) => i.enabled).map((i) => i.host));
        const text = q.text?.toLowerCase() ?? '';
        return db.listings.filter((l) => on.has(l.indexer)
          && (!text || [l.name, l.description, l.host, ...l.games, ...l.tags].join(' ').toLowerCase().includes(text))
          && (!q.game || l.games.includes(q.game)) && (!q.language || l.language === q.language) && (!q.region || l.region === q.region)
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
      list: () => call('servers', () => db.instances),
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
    },
    accounts: {
      signIn: (id, user, password) => call('accounts', () => {
        if (!user.trim() || !password) return { kind: 'error' as const, message: 'Enter your username and password.' };
        if (password === 'wrong') return { kind: 'error' as const, message: 'Username or password is incorrect.' };
        if (id === 'milsim') return { kind: 'two-factor' as const, challenge: 'mock-challenge' };
        const account = { serverId: id, displayName: user, username: user.toLowerCase(), email: null, twoFactor: false };
        accounts.set(id, account); setServerState(id, 'authenticated');
        return { kind: 'ok' as const, account };
      }),
      verifyTwoFactor: (id, _challenge, code) => call('accounts', () => {
        if (!/^\d{6}$/.test(code) || code === '000000') return { kind: 'error' as const, message: 'That code is not valid. Codes are 6 digits.' };
        const account = { serverId: id, displayName: 'Kestrel', username: 'kestrel', email: null, twoFactor: true };
        accounts.set(id, account); setServerState(id, 'authenticated');
        return { kind: 'ok' as const, account };
      }),
      register: (id, input) => call('accounts', () => {
        if (input.password.length < 12) return { kind: 'error' as const, message: 'Use at least 12 characters for your password.' };
        if (db.capabilities[id]?.registration === 'closed') return { kind: 'error' as const, message: 'This server is not accepting new accounts.' };
        if (db.capabilities[id]?.registration === 'application') { setServerState(id, 'pending-approval'); return { kind: 'pending' as const, applicationId: nextId('app') }; }
        const account = { serverId: id, displayName: input.displayName, username: input.username, email: input.email ?? null, twoFactor: false };
        accounts.set(id, account); setServerState(id, 'authenticated');
        return { kind: 'ok' as const, account };
      }),
      requestPasswordReset: () => call('accounts', () => undefined),
      signOut: (id) => call('accounts', () => { accounts.delete(id); setServerState(id, 'signed-out'); }),
      account: (id) => call('accounts', () => accounts.get(id) ?? null),
      listSessions: () => call('accounts', () => [
        { id: 's1', device: 'Desktop · Windows 11', platform: 'windows' as const, lastActive: new Date().toISOString(), current: true },
        { id: 's2', device: 'Laptop · Fedora 41', platform: 'linux' as const, lastActive: new Date(Date.now() - 3 * 864e5).toISOString(), current: false },
      ]),
      revokeSession: () => call('accounts', () => undefined),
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
      listRoles: (cid) => call('admin', () => db.roles.filter((r) => r.communityId === cid).sort((a, b) => a.position - b.position)),
      saveRole: (role) => call('admin', () => { const i = db.roles.findIndex((r) => r.id === role.id); if (i >= 0) db.roles[i] = role; else db.roles.push(role); return role; }),
      reorderRoles: (_c, ids) => call('admin', () => { ids.forEach((id, position) => { const r = db.roles.find((x) => x.id === id); if (r) r.position = position; }); }),
      listApplications: (cid) => call('admin', () => db.applications.filter((a) => a.communityId === cid)),
      decideApplication: (id, decision) => call('admin', () => { const a = db.applications.find((x) => x.id === id) ?? notFound('Application'); a.status = decision; return a; }),
      moderationLog: () => call('admin', () => db.modLog),
      kick: () => call('admin', () => undefined),
      ban: () => call('admin', () => undefined),
      unban: () => call('admin', () => undefined),
      archiveChannel: (id, archived) => call('admin', () => { const c = db.channels.find((x) => x.id === id); if (c) c.archived = archived; }),
      importDiscordTemplate: (url) => call('admin', () => { if (!/discord\.new\/\w+/.test(url)) throw new Error('Not a discord.new template link'); return { categories: 4, channels: 17, roles: 6 }; }),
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
