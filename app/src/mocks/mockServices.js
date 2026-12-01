import * as d from './data';
/**
 * In-memory mock of the backend. Every call is async with jittered latency so
 * loading states are exercised. Set `?mockFail=messaging` in the URL to make a
 * service reject (exercises error states).
 */
const latency = () => new Promise((r) => setTimeout(r, 120 + Math.random() * 260));
const failing = () => new URLSearchParams(location.search).get('mockFail')?.split(',') ?? [];
async function call(service, fn) {
    await latency();
    if (failing().includes(service))
        throw new Error(`Mock ${service} service unavailable`);
    return structuredClone(fn());
}
const notFound = (what) => { throw new Error(`${what} not found`); };
let seq = 1000;
const nextId = (p) => `${p}${++seq}`;
export function createMockServices() {
    const db = structuredClone({ ...d });
    const availability = new Map();
    const listeners = new Set();
    let conn = 'online';
    const emit = (e) => listeners.forEach((l) => l(e));
    const patchMessage = (id, fn) => {
        const m = db.messages.find((x) => x.id === id) ?? notFound('Message');
        fn(m);
        emit({ type: 'message.updated', message: structuredClone(m) });
        return m;
    };
    // Dev helper: window.__muster.setConnection('reconnecting')
    window.__muster = {
        setConnection(s) { conn = s; emit({ type: 'connection.state', state: s }); },
    };
    return {
        identity: {
            me: () => call('identity', () => db.users.find((u) => u.id === d.ME_ID) ?? notFound('User')),
            getUsers: (ids) => call('identity', () => db.users.filter((u) => ids.includes(u.id))),
            setPresence: (p) => call('identity', () => { const me = db.users.find((u) => u.id === d.ME_ID); if (me)
                me.presence = p; }),
        },
        communities: {
            listInstances: () => call('communities', () => db.instances),
            listMyCommunities: () => call('communities', () => db.communities),
            getGroups: (cid) => call('communities', () => db.groups.filter((g) => g.communityId === cid)),
            getChannels: (cid) => call('communities', () => db.channels.filter((c) => c.communityId === cid)),
            getChannel: (id) => call('communities', () => db.channels.find((c) => c.id === id) ?? notFound('Channel')),
            listDirectChannels: () => call('communities', () => db.channels.filter((c) => c.communityId === null)),
            markRead: (id) => call('communities', () => { const c = db.channels.find((x) => x.id === id); if (c) {
                c.unreadCount = 0;
                c.mentionCount = 0;
            } }),
        },
        messaging: {
            listMessages: (cid) => call('messaging', () => ({ items: db.messages.filter((m) => m.channelId === cid), nextCursor: null })),
            send: (cid, body, opts) => call('messaging', () => {
                if (conn !== 'online')
                    throw new Error('Offline: message kept as draft');
                const m = { id: nextId('m'), channelId: cid, authorId: d.ME_ID, body, markup: opts?.markup ?? 'markdown', createdAt: new Date().toISOString(), editedAt: null, replyToId: opts?.replyToId ?? null, threadReplyCount: 0, pinned: false, reactions: [], attachments: [], embeds: [] };
                db.messages.push(m);
                emit({ type: 'message.created', message: structuredClone(m) });
                return m;
            }),
            edit: (id, body) => call('messaging', () => patchMessage(id, (m) => { m.body = body; m.editedAt = new Date().toISOString(); })),
            remove: (id) => call('messaging', () => { db.messages = db.messages.filter((m) => m.id !== id); }),
            toggleReaction: (id, emoji) => call('messaging', () => patchMessage(id, (m) => {
                const r = m.reactions.find((x) => x.emoji === emoji);
                if (!r)
                    m.reactions.push({ emoji, count: 1, byMe: true });
                else {
                    r.count += r.byMe ? -1 : 1;
                    r.byMe = !r.byMe;
                    m.reactions = m.reactions.filter((x) => x.count > 0);
                }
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
            setRsvp: (id, rsvp) => call('calendar', () => { const e = db.events.find((x) => x.id === id) ?? notFound('Event'); if (e.myRsvp === 'going')
                e.goingCount--; if (rsvp === 'going')
                e.goingCount++; e.myRsvp = rsvp; return e; }),
            createEvent: (input) => call('calendar', () => { const e = { ...input, id: nextId('e'), goingCount: 1, maybeCount: 0, myRsvp: 'going' }; db.events.push(e); return e; }),
            getAvailability: (groupId, weekStart) => call('calendar', () => {
                const out = [];
                ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'].forEach((day, di) => {
                    for (let hour = 17; hour < 24; hour++) {
                        const key = `${groupId}:${weekStart}:${day}:${hour}`;
                        out.push(availability.get(key) ?? { day, hour, availableCount: (di * 7 + hour * 3) % 12 + (hour >= 19 && hour <= 21 ? 5 : 0), memberCount: 19, mine: false });
                    }
                });
                return out;
            }),
            toggleMyAvailability: (groupId, day, hour) => call('calendar', () => {
                const key = `${groupId}:week:${day}:${hour}`;
                const cur = availability.get(key) ?? { day, hour, availableCount: 6, memberCount: 19, mine: false };
                const next = { ...cur, mine: !cur.mine, availableCount: cur.availableCount + (cur.mine ? -1 : 1) };
                availability.set(key, next);
                return next;
            }),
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
            listTasks: (cid) => call('collaboration', () => db.tasks.filter((t) => cid === null ? t.assigneeId === d.ME_ID : t.channelId === cid)),
            updateTask: (id, patch) => call('collaboration', () => Object.assign(db.tasks.find((t) => t.id === id) ?? notFound('Task'), patch)),
            listPolls: (cid) => call('collaboration', () => db.polls.filter((p) => p.channelId === cid)),
            vote: (id, i) => call('collaboration', () => { const p = db.polls.find((x) => x.id === id) ?? notFound('Poll'); p.myVote = i; return p; }),
            getForm: (cid) => call('collaboration', () => db.forms.find((f) => f.channelId === cid) ?? notFound('Form')),
            submitForm: (id, answers) => call('collaboration', () => { const f = db.forms.find((x) => x.id === id) ?? notFound('Form'); for (const field of f.fields) {
                const v = answers[field.id]?.trim() ?? '';
                if (field.required && !v)
                    throw new Error(`${field.label} is required`);
                if (field.minLength && v.length < field.minLength)
                    throw new Error(`${field.label} needs at least ${field.minLength} characters`);
            } f.myResponse = answers; f.responseCount++; return f; }),
        },
        federation: {
            searchDirectory: (q) => call('federation', () => db.directory.filter((c) => (!q.text || (c.name + c.description).toLowerCase().includes(q.text.toLowerCase())) && (!q.game || c.games.includes(q.game)) && (!q.language || c.language === q.language) && (!q.region || c.region === q.region) && (!q.recruitingOnly || c.recruitment !== 'closed'))),
            lookupInstance: (h) => call('federation', () => { const host = h.replace(/^https?:\/\//, '').split('/')[0]?.toLowerCase() ?? ''; return db.instances.find((i) => i.host === host) ?? notFound(`Instance ${host}`); }),
            join: (id) => call('federation', () => { const c = db.directory.find((x) => x.id === id); if (c)
                c.myRole = 'Member'; }),
            apply: () => call('federation', () => undefined),
        },
        administration: {
            listRoles: (cid) => call('admin', () => db.roles.filter((r) => r.communityId === cid).sort((a, b) => a.position - b.position)),
            saveRole: (role) => call('admin', () => { const i = db.roles.findIndex((r) => r.id === role.id); if (i >= 0)
                db.roles[i] = role;
            else
                db.roles.push(role); return role; }),
            reorderRoles: (_c, ids) => call('admin', () => { ids.forEach((id, position) => { const r = db.roles.find((x) => x.id === id); if (r)
                r.position = position; }); }),
            listApplications: (cid) => call('admin', () => db.applications.filter((a) => a.communityId === cid)),
            decideApplication: (id, decision) => call('admin', () => { const a = db.applications.find((x) => x.id === id) ?? notFound('Application'); a.status = decision; return a; }),
            moderationLog: () => call('admin', () => db.modLog),
            kick: () => call('admin', () => undefined),
            ban: () => call('admin', () => undefined),
            unban: () => call('admin', () => undefined),
            archiveChannel: (id, archived) => call('admin', () => { const c = db.channels.find((x) => x.id === id); if (c)
                c.archived = archived; }),
            importDiscordTemplate: (url) => call('admin', () => { if (!/discord\.new\/\w+/.test(url))
                throw new Error('Not a discord.new template link'); return { categories: 4, channels: 17, roles: 6 }; }),
        },
        notifications: {
            list: () => call('notifications', () => db.notifications),
            markRead: (ids, read) => call('notifications', () => { db.notifications.forEach((n) => { if (ids.includes(n.id))
                n.read = read; }); }),
            snooze: (id, until) => call('notifications', () => { const n = db.notifications.find((x) => x.id === id); if (n)
                n.snoozedUntil = until; }),
        },
        realtime: {
            subscribe(l) { listeners.add(l); return () => listeners.delete(l); },
            state: () => conn,
        },
    };
}
