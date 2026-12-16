import { describe, expect, it, vi } from 'vitest';
import { QueryClient } from '@tanstack/react-query';
import type { RealtimeEvent } from '@/services/types';
import { qk } from '@/hooks/queries';

let push: (e: RealtimeEvent) => void = () => undefined;
let serverChanged: (serverId: string, state?: string) => void = () => undefined;
vi.mock('@/services/container', () => ({
  services: () => ({
    servers: { subscribe: (cb: (serverId: string, state?: string) => void) => { serverChanged = cb; return () => undefined; } },
    realtime: { subscribe: (listener: (e: RealtimeEvent) => void) => { push = listener; return () => undefined; } },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));

const { bindRealtime } = await import('./realtime');
const { useTyping } = await import('@/stores/typingStore');
const { draftKey, useDocumentDrafts } = await import('@/stores/documentDraftStore');
const message = (channelId: string, authorId: string | null) => ({
  id: 'm9', channelId, authorId, body: 'hi', markup: 'markdown' as const, createdAt: '2026-12-11T10:00:00Z', editedAt: null,
  replyToId: null, threadReplyCount: 0, pinned: false, reactions: [], attachments: [], embeds: [],
});

describe('bindRealtime', () => {
  it('refreshes the channel a deleted message was in, and the voice channel someone joined, changed or left', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    push({ type: 'message.deleted', messageId: 'm1', channelId: 'c1' });
    push({ type: 'voice.joined', communityId: 'k', channelId: 'v1', userId: 'u' });
    push({ type: 'voice.updated', communityId: 'k', channelId: 'v2', userId: 'u' });
    push({ type: 'voice.left', communityId: 'k', channelId: 'v3', userId: 'u' });
    expect(spy.mock.calls.map(([filters]) => filters?.queryKey)).toEqual([
      // Loaded pages are patched in place (see below); only that channel's search results refetch.
      [...qk.messages('c1'), 'search'], qk.rooms('v1'), qk.rooms('v2'), qk.rooms('v3'),
    ]);
  });

  it('forgets who "me" is when any server signs in or out', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    serverChanged('https://a.example');
    const keys = spy.mock.calls.map(([filters]) => filters?.queryKey);
    // Only that server's "me" and the primary one: never every server's at once.
    expect(keys).toContainEqual(qk.me('https://a.example'));
    expect(keys).toContainEqual(qk.me());
    expect(keys).not.toContainEqual(['me']);
  });

  it('drops every cached answer from a server once its session ends, and keeps other servers\' answers', () => {
    const qc = new QueryClient();
    const A = 'https://a.example';
    qc.setQueryData(qk.messages(`${A}|dm1`), { pages: [], pageParams: [] });
    qc.setQueryData(qk.channel(`${A}|dm1`), { id: `${A}|dm1` });
    qc.setQueryData(qk.permissions(`${A}|k1`), ['manage_channels']);
    qc.setQueryData(qk.users([`${A}|u1`]), [{ id: `${A}|u1` }]);
    qc.setQueryData(qk.messages('https://b.example|c1'), { pages: [], pageParams: [] });
    bindRealtime(qc);
    serverChanged(A, 'authenticated');
    expect(qc.getQueryData(qk.messages(`${A}|dm1`))).toBeDefined();
    serverChanged(A, 'signed-out');
    expect(qc.getQueryCache().findAll().map((q) => q.queryKey)).toEqual([qk.messages('https://b.example|c1')]);
  });

  it("keeps another server's answer whose key only mentions the signed-out server inside its text", () => {
    const qc = new QueryClient();
    const A = 'https://a.example';
    const B = 'https://b.example';
    // A search on B for text that happens to hold A's tagged id: B's answer, not A's.
    const onB = [...qk.messages(`${B}|c1`), 'search', `see ${A}|u1`];
    qc.setQueryData(onB, []);
    qc.setQueryData(qk.messages(`${A}|c1`), { pages: [], pageParams: [] });
    bindRealtime(qc);
    serverChanged(A, 'signed-out');
    expect(qc.getQueryCache().findAll().map((q) => q.queryKey)).toEqual([onB]);
  });

  it("takes the signed-out server's conversations and notifications off the merged lists at once", () => {
    const qc = new QueryClient();
    const A = 'https://a.example';
    const B = 'https://b.example';
    qc.setQueryData(qk.dms, [{ id: `${A}|d1` }, { id: `${B}|d2` }]);
    qc.setQueryData([...qk.notifications, 'newest'], [{ id: `${A}|n1` }, { id: `${B}|n2` }]);
    bindRealtime(qc);
    serverChanged(A, 'signed-out');
    expect(qc.getQueryData(qk.dms)).toEqual([{ id: `${B}|d2` }]);
    expect(qc.getQueryData([...qk.notifications, 'newest'])).toEqual([{ id: `${B}|n2` }]);
  });

  it("drops the signed-out server's people from user lists that mix servers", () => {
    const qc = new QueryClient();
    const A = 'https://z.example';
    const B = 'https://b.example';
    const mixed = qk.users([`${B}|u9`, `${A}|u1`]);
    expect(mixed[1]).toBe(`${B}|u9,${A}|u1`); // the key names B first
    qc.setQueryData(mixed, [{ id: `${A}|u1`, displayName: 'Alice' }, { id: `${B}|u9`, displayName: 'Bea' }]);
    bindRealtime(qc);
    serverChanged(A, 'signed-out');
    expect(qc.getQueryData(mixed)).toEqual([{ id: `${B}|u9`, displayName: 'Bea' }]);
  });

  it("asks user lists again when a server signs back in, so its people's names return", () => {
    const qc = new QueryClient();
    const A = 'https://z.example';
    const B = 'https://b.example';
    // A list that also names another server keeps its place; it only loses A's people at sign-out.
    const list = qk.users([`${B}|u9`, `${A}|u1`]);
    qc.setQueryData(list, [{ id: `${A}|u1`, displayName: 'Alice' }, { id: `${B}|u9`, displayName: 'Bea' }]);
    bindRealtime(qc);
    serverChanged(A, 'signed-out');
    serverChanged(A, 'authenticated');
    expect(qc.getQueryState(list)?.isInvalidated).toBe(true);
  });

  it("drops alice's identity, settings and her part of the merged lists when she signs out", () => {
    const qc = new QueryClient();
    const A = 'https://a.example';
    const B = 'https://b.example';
    const alice = { id: `${A}|u1`, displayName: 'Alice' };
    for (const key of [qk.me(A), qk.me(), qk.sessions(A), qk.directMessages(A), qk.communityKinds(A)]) qc.setQueryData(key, alice);
    qc.setQueryData(qk.tasks(null), [{ id: `${A}|t1` }, { id: `${B}|t2` }]);
    qc.setQueryData(qk.eventsIn('2026-12-01', '2026-12-31'), [{ id: `${A}|e1` }]);
    qc.setQueryData(qk.live(), [{ id: `${A}|s1` }]);
    qc.setQueryData(qk.docTree(), [{ id: `${A}|p1` }]);
    qc.setQueryData(qk.me(B), { id: `${B}|u9` });
    bindRealtime(qc);
    serverChanged(A, 'signed-out');
    expect(qc.getQueryCache().findAll().filter((q) => q.state.data !== undefined).map((q) => q.queryKey)).toEqual([qk.me(B)]);
  });

  // Guard, not a regression test: nothing here touches drafts, and it must stay that way.
  it("keeps the account's unsaved drafts when its session ends (expiry or sign-out)", () => {
    const key = draftKey('https://a.example|u1', 'https://a.example|d1');
    useDocumentDrafts.setState({ drafts: {} });
    useDocumentDrafts.getState().setDraft(key, 'mine', 1);
    bindRealtime(new QueryClient());
    serverChanged('https://a.example', 'signed-out');
    expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual([key]);
  });

  it('keeps the cache when a server is only unreachable, incompatible or disconnected: the account did not change', () => {
    const qc = new QueryClient();
    const A = 'https://a.example';
    qc.setQueryData(qk.messages(`${A}|c1`), { pages: [], pageParams: [] });
    qc.setQueryData(qk.me(A), { id: `${A}|u1` });
    bindRealtime(qc);
    for (const state of ['unavailable', 'incompatible', 'disconnected', 'connecting']) serverChanged(A, state);
    expect(qc.getQueryData(qk.messages(`${A}|c1`))).toBeDefined();
    expect(qc.getQueryData(qk.me(A))).toBeDefined();
  });

  it('reloads the community lists when a server signs in or out', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    serverChanged('https://a.example');
    const keys = spy.mock.calls.map(([filters]) => filters?.queryKey);
    for (const key of [qk.communities, ['groups'], ['channels'], ['channel']]) expect(keys).toContainEqual(key);
  });

  it('refreshes unread counts when a message arrives (only its community\'s list) or a channel is read', () => {
    const qc = new QueryClient();
    const text = (id: string, communityId: string) => ({ id, type: 'text', name: id, topic: '', communityId, groupId: null, categoryId: null, archived: false, unreadCount: 0, mentionCount: 0 });
    qc.setQueryData(qk.channels('k1'), [text('c1', 'k1')]);
    qc.setQueryData(qk.channels('k2'), [text('c9', 'k2')]);
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    push({ type: 'message.created', message: message('c1', 'u1') });
    const keys = () => spy.mock.calls.map(([filters]) => JSON.stringify(filters?.queryKey));
    expect(keys()).toContain(JSON.stringify([...qk.messages('c1'), 'search']));
    expect(keys().filter((k) => k.startsWith('["channels"'))).toEqual([JSON.stringify(qk.channels('k1'))]);
    push({ type: 'channel.read', channelId: 'c2', lastReadId: 'm1' });
    expect(keys()).toContain('["channels"]');
  });

  const dmKeys = (spy: { mock: { calls: unknown[][] } }) =>
    spy.mock.calls.filter(([f]) => JSON.stringify((f as { queryKey?: unknown })?.queryKey) === JSON.stringify(qk.dms)).length;
  const dmChannel = (id: string) => ({ id, type: 'dm', name: 'Bob', topic: '', communityId: null, groupId: null, categoryId: null, archived: false, unreadCount: 0, mentionCount: 0 });

  it('refreshes the conversation list for a known conversation, or a channel it does not know (a new one)', () => {
    const qc = new QueryClient();
    qc.setQueryData(qk.dms, [dmChannel('dm1')]);
    qc.setQueryData(qk.channels('k1'), [{ ...dmChannel('c1'), type: 'text', communityId: 'k1' }]);
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    push({ type: 'message.created', message: message('dm1', 'u2') });
    push({ type: 'channel.read', channelId: 'dm1', lastReadId: 'm9' });
    expect(dmKeys(spy)).toBe(2);
    push({ type: 'message.created', message: message('dm-new', 'u3') });
    expect(dmKeys(spy)).toBe(3);
  });

  it('leaves the conversation list alone for messages in community channels', () => {
    const qc = new QueryClient();
    qc.setQueryData(qk.dms, [dmChannel('dm1')]);
    qc.setQueryData(qk.channels('k1'), [{ ...dmChannel('c1'), type: 'text', communityId: 'k1' }]);
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    push({ type: 'message.created', message: message('c1', 'u2') });
    push({ type: 'channel.read', channelId: 'c1', lastReadId: 'm9' });
    expect(dmKeys(spy)).toBe(0);
  });

  it("refreshes a topic's pages and its forum's topic list on thread events and on posts in it", () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    const keys = () => spy.mock.calls.map(([f]) => JSON.stringify(f?.queryKey));
    push({ type: 'forum.thread.updated', thread: { id: 't1', channelId: 'f1', title: 'T', tags: [], authorId: null, replyCount: 0, lastActivityAt: '2026-12-11T10:00:00Z', pinned: true, locked: false } });
    expect(keys()).toEqual(expect.arrayContaining([JSON.stringify(['topics', 'f1']), JSON.stringify(['topicPage', 't1'])]));
    spy.mockClear();
    push({ type: 'forum.thread.deleted', threadId: 't2', channelId: 'f1' });
    expect(keys()).toEqual(expect.arrayContaining([JSON.stringify(['topics', 'f1']), JSON.stringify(['topicPage', 't2'])]));
    spy.mockClear();
    push({ type: 'message.created', message: { ...message('f1', 'u2'), threadId: 't3' } });
    expect(keys()).toEqual(expect.arrayContaining([JSON.stringify(['topics', 'f1']), JSON.stringify(['topicPage', 't3'])]));
  });

  it('a forum thread event or a thread post refreshes the forum board', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    const keys = () => spy.mock.calls.map(([f]) => JSON.stringify(f?.queryKey));
    push({ type: 'forum.thread.created', thread: { id: 't1', channelId: 'f1', title: 'T', tags: [], authorId: null, replyCount: 0, lastActivityAt: '2026-12-11T10:00:00Z', pinned: false, locked: false } });
    expect(keys()).toContain(JSON.stringify(['forumSummaries']));
    spy.mockClear();
    push({ type: 'forum.thread.deleted', threadId: 't2', channelId: 'f1' });
    expect(keys()).toContain(JSON.stringify(['forumSummaries']));
    spy.mockClear();
    push({ type: 'message.created', message: { ...message('f1', 'u2'), threadId: 't3' } });
    expect(keys()).toContain(JSON.stringify(['forumSummaries']));
    spy.mockClear();
    push({ type: 'message.created', message: message('c9', 'u2') });
    expect(keys()).not.toContain(JSON.stringify(['forumSummaries']));
  });

  it('refreshes conversations, notifications and members when a server signs in or out', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    serverChanged('https://a.example');
    const keys = spy.mock.calls.map(([filters]) => JSON.stringify(filters?.queryKey));
    expect(keys).toContain(JSON.stringify(qk.dms));
    expect(keys).toContain(JSON.stringify(qk.notifications));
    expect(keys).toContain(JSON.stringify(['members']));
  });

  it("tracks typing and clears it when the member's message arrives", () => {
    const qc = new QueryClient();
    bindRealtime(qc);
    push({ type: 'typing.started', channelId: 'c7', userId: 'u2' });
    expect(useTyping.getState().typingIn('c7')).toEqual(['u2']);
    push({ type: 'message.created', message: message('c7', 'u2') });
    expect(useTyping.getState().typingIn('c7')).toEqual([]);
  });

  it('applies message events to the loaded pages instead of refetching them all', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    const old = { ...message('c8', 'u1'), id: 'm1', body: 'first' };
    qc.setQueryData(qk.messages('c8'), { pages: [{ items: [old], nextCursor: 'p2' }, { items: [{ ...old, id: 'm0' }], nextCursor: null }], pageParams: [undefined, 'p2'] });
    bindRealtime(qc);
    push({ type: 'message.created', message: { ...message('c8', 'u2'), id: 'm2', body: 'new' } });
    push({ type: 'message.updated', message: { ...old, body: 'first, edited' } });
    push({ type: 'message.deleted', messageId: 'm0', channelId: 'c8' });
    const data = qc.getQueryData<{ pages: { items: { id: string; body: string }[] }[] }>(qk.messages('c8'));
    expect(data?.pages.map((p) => p.items.map((m) => `${m.id}:${m.body}`))).toEqual([['m2:new', 'm1:first, edited'], []]);
    expect(spy.mock.calls.map(([f]) => f?.queryKey)).not.toContainEqual(qk.messages('c8'));
  });

  it('clears the unread count in place when my read reaches the newest message it holds', () => {
    const qc = new QueryClient();
    qc.setQueryData(qk.messages('c1'), { pages: [{ items: [{ ...message('c1', 'u2'), id: 'm9' }], nextCursor: null }], pageParams: [undefined] });
    qc.setQueryData(qk.channels('k1'), [{ ...dmChannel('c1'), type: 'text', communityId: 'k1', unreadCount: 1, mentionCount: 1 }]);
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    push({ type: 'channel.read', channelId: 'c1', lastReadId: 'm9' });
    expect(spy.mock.calls.map(([f]) => JSON.stringify(f?.queryKey))).not.toContain('["channels"]');
    expect(qc.getQueryData<{ unreadCount: number; mentionCount: number }[]>(qk.channels('k1'))?.[0]).toMatchObject({ unreadCount: 0, mentionCount: 0 });
    // A read that stops short of what this client holds still asks the server.
    push({ type: 'channel.read', channelId: 'c1', lastReadId: 'm8' });
    expect(spy.mock.calls.map(([f]) => JSON.stringify(f?.queryKey))).toContain('["channels"]');
  });

  const post = { id: 'p2', threadId: 't3', authorId: 'u2', body: 'Reply', markup: 'markdown' as const, createdAt: '2026-12-11T10:00:00Z', editedAt: null, replyToId: null };

  it('refreshes the open topic page and the board when a forum post is edited or deleted', () => {
    const qc = new QueryClient();
    qc.setQueryData(qk.topicPage('t3', 2), { thread: { id: 't3', channelId: 'f1' }, posts: [{ ...post, id: 't3', number: 21 }, { ...post, number: 22 }], authors: {}, page: 2, pageCount: 2, total: 22 });
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    const keys = () => spy.mock.calls.map(([f]) => JSON.stringify(f?.queryKey));
    push({ type: 'message.updated', message: { ...message('f1', 'u2'), id: 'p2', threadId: 't3' } });
    expect(keys()).toEqual(expect.arrayContaining([JSON.stringify(['topicPage', 't3']), JSON.stringify(['topics', 'f1']), JSON.stringify(['forumSummaries'])]));
    spy.mockClear();
    push({ type: 'message.deleted', messageId: 'p2', channelId: 'f1' });
    expect(keys()).toEqual(expect.arrayContaining([JSON.stringify(['topicPage', 't3']), JSON.stringify(['topics', 'f1']), JSON.stringify(['forumSummaries'])]));
  });

  it("shows a member's new presence in the loaded member lists without refetching them", () => {
    const qc = new QueryClient();
    const user = (id: string) => ({ id, handle: id, instanceHost: 'a.example', displayName: id, presence: 'offline', activity: null });
    qc.setQueryData(qk.members('k1'), [user('u1'), user('u2')]);
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    push({ type: 'presence.changed', userId: 'u2', presence: 'online' });
    expect(qc.getQueryData<{ presence: string }[]>(qk.members('k1'))?.map((u) => u.presence)).toEqual(['offline', 'online']);
    expect(spy.mock.calls.map(([f]) => f?.queryKey?.[0])).not.toContain('members');
  });

  it('refreshes the gallery when a message with files arrives', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    const keys = () => spy.mock.calls.map(([f]) => JSON.stringify(f?.queryKey));
    push({ type: 'message.created', message: message('g1', 'u2') });
    expect(keys()).not.toContain(JSON.stringify(['media', 'g1']));
    const file = { id: 'a1', name: 'shot.png', contentType: 'image/png', size: 1, url: '' };
    push({ type: 'message.created', message: { ...message('g1', 'u2'), id: 'm10', attachments: [file] } as never });
    expect(keys()).toContain(JSON.stringify(['media', 'g1']));
  });
});
