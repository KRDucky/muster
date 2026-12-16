import { describe, expect, it } from 'vitest';
import { createForums } from './forums';
import { fakeApi, page, wireMessage } from './fakeApi.testutil';
import { tag } from './scopedId';

const A = 'https://a.example';
const wireThread = (id: string, extra: object = {}) => ({
  id, channelId: 'c1', title: `Thread ${id}`, tags: ['Guide'], authorId: 'u1', replyCount: 1,
  createdAt: '2026-12-11T10:00:00Z', lastActivityAt: '2026-12-11T11:00:00Z', pinned: false, locked: false, ...extra,
});

describe('live forums', () => {
  it('lists threads across pages, tagged, with a deleted author as null', async () => {
    let n = 0;
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/c1/threads': () => (n++ === 0 ? { items: [wireThread('t1')], nextCursor: 'p2' } : page([wireThread('t2', { authorId: null })])) } });
    const threads = await createForums(api).listThreads(tag(A, 'c1'));
    expect(threads.map((t) => [t.id, t.channelId, t.authorId])).toEqual([[tag(A, 't1'), tag(A, 'c1'), tag(A, 'u1')], [tag(A, 't2'), tag(A, 'c1'), null]]);
    expect(calls[1]?.settings.query?.get('cursor')).toBe('p2');
  });

  it('opens a thread with every post, oldest first, as posts of that thread', async () => {
    let n = 0;
    const att = { id: 'f1', name: 'a.png', sizeBytes: 1, kind: 'image', url: '/api/v1/files/f1' };
    const { api } = fakeApi({ [A]: {
      'GET /threads/t1': wireThread('t1'),
      'GET /threads/t1/posts': () => (n++ === 0 ? { items: [wireMessage('t1', { threadId: 't1' })], nextCursor: 'p2' } : page([wireMessage('m2', { threadId: 't1', replyToId: 't1', attachments: [att] })])),
    } });
    const { thread, posts } = await createForums(api).getThread(tag(A, 't1'));
    expect(thread.title).toBe('Thread t1');
    expect(posts.map((p) => [p.id, p.threadId, p.replyToId])).toEqual([[tag(A, 't1'), tag(A, 't1'), null], [tag(A, 'm2'), tag(A, 't1'), tag(A, 't1')]]);
    expect(posts[1]?.attachments?.[0]?.id).toBe(tag(A, 'f1'));
  });

  it('starts a thread and replies, once each even if retried', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /channels/c1/threads': wireThread('t9'), 'POST /threads/t9/posts': wireMessage('m3', { threadId: 't9' }) } });
    const forums = createForums(api);
    const t = await forums.createThread(tag(A, 'c1'), { title: 'Loadouts', tags: ['Guide', 'C2'], body: 'Here' });
    expect(t.id).toBe(tag(A, 't9'));
    expect(calls[0]?.body).toEqual({ title: 'Loadouts', tags: ['Guide', 'C2'], body: 'Here', markup: 'markdown' });
    expect(calls[0]?.settings.idempotencyKey).toBeTruthy();
    const p = await forums.reply(tag(A, 't9'), 'Thanks', { replyToId: tag(A, 't9') });
    expect(p.threadId).toBe(tag(A, 't9'));
    expect(calls[1]?.body).toEqual({ body: 'Thanks', markup: 'markdown', replyToId: 't9' });
    expect(calls[1]?.settings.idempotencyKey).toBeTruthy();
  });

  it('changes only the given thread fields, and deletes', async () => {
    const { api, calls } = fakeApi({ [A]: { 'PATCH /threads/t1': wireThread('t1', { pinned: true }), 'DELETE /threads/t1': undefined } });
    const forums = createForums(api);
    expect((await forums.updateThread(tag(A, 't1'), { pinned: true })).pinned).toBe(true);
    expect(calls[0]?.body).toEqual({ pinned: true });
    await forums.deleteThread(tag(A, 't1'));
    expect(calls[1]).toMatchObject({ method: 'DELETE', path: '/threads/t1' });
  });

  it("reads a community's forum board, tagging every id", async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /communities/k1/forums': { forums: [
      { channelId: 'c1', archived: false, threadCount: 2, postCount: 4, lastActivityAt: '2026-12-12T10:00:00Z', latestThread: { id: 't1', title: 'Loadouts', authorId: null, lastActivityAt: '2026-12-12T10:00:00Z' }, unread: true },
      { channelId: 'c2', archived: true, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null, unread: false },
    ], newestMemberId: 'u7' } } });
    const board = await createForums(api).getForumSummaries(tag(A, 'k1'));
    expect(calls).toHaveLength(1);
    expect(board).toEqual({
      forums: [
        { channelId: tag(A, 'c1'), archived: false, threadCount: 2, postCount: 4, lastActivityAt: '2026-12-12T10:00:00Z', latestThread: { id: tag(A, 't1'), title: 'Loadouts', authorId: null, lastActivityAt: '2026-12-12T10:00:00Z' }, unread: true },
        { channelId: tag(A, 'c2'), archived: true, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null, unread: false },
      ],
      newestMemberId: tag(A, 'u7'),
    });
  });

  it('reads a numbered page of topics as cards, tagging the people on them', async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/c1/threads': { items: [wireThread('t1', {
      preview: 'Hello', lastPostNumber: 7, lastPosterId: 'u2', recentRepliers: ['u2', 'u3'], replierCount: 4, unread: true, firstUnreadNumber: 5,
    })], tags: ['Bug', 'Guide'], page: 2, pageCount: 3, total: 60 } } });
    const listed = await createForums(api).listTopics(tag(A, 'c1'), 2);
    expect(calls[0]?.settings.query?.get('page')).toBe('2');
    expect(calls[0]?.settings.query?.has('tag')).toBe(false);
    expect(listed).toMatchObject({ page: 2, pageCount: 3, total: 60, tags: ['Bug', 'Guide'] });
    expect(listed.items[0]).toMatchObject({
      id: tag(A, 't1'), preview: 'Hello', lastPostNumber: 7, lastPosterId: tag(A, 'u2'), recentRepliers: [tag(A, 'u2'), tag(A, 'u3')],
      replierCount: 4, unread: true, firstUnreadNumber: 5,
    });
  });

  it('asks the server for one tag across every page', async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/c1/threads': { items: [], tags: ['Bug'], page: 1, pageCount: 0, total: 0 } } });
    await createForums(api).listTopics(tag(A, 'c1'), 1, 'Bug');
    expect(calls[0]?.settings.query?.get('tag')).toBe('Bug');
  });

  it('reads a page of a topic with post numbers and author stats', async () => {
    const { api, calls } = fakeApi({ [A]: {
      'GET /threads/t1': wireThread('t1'),
      'GET /threads/t1/posts': { items: [wireMessage('m41', { threadId: 't1', postNumber: 41 })], authors: { u1: { postCount: 38, joinedAt: '2026-11-02T00:00:00Z' } }, page: 3, pageCount: 3, total: 45 },
    } });
    const page = await createForums(api).getTopicPage(tag(A, 't1'), 3);
    expect(calls.find((c) => c.path === '/threads/t1/posts')?.settings.query?.get('page')).toBe('3');
    expect(page.thread.id).toBe(tag(A, 't1'));
    expect(page.posts.map((p) => [p.id, p.number])).toEqual([[tag(A, 'm41'), 41]]);
    expect(page.authors).toEqual({ [tag(A, 'u1')]: { postCount: 38, joinedAt: '2026-11-02T00:00:00Z' } });
    expect(page).toMatchObject({ page: 3, pageCount: 3, total: 45 });
  });

  it('marks a topic and a forum area read, and locates a post', async () => {
    const { api, calls } = fakeApi({ [A]: {
      'POST /threads/t1/read': undefined,
      'POST /communities/k1/forums/read': undefined,
      'GET /forum-posts/m41': { threadId: 't1', channelId: 'c1', postNumber: 41, page: 3 },
    } });
    const forums = createForums(api);
    await forums.markTopicRead(tag(A, 't1'), 20);
    expect(calls[0]?.body).toEqual({ number: 20 });
    await forums.markForumAreaRead(tag(A, 'k1'), null);
    expect(calls[1]?.body).toEqual({ groupId: null });
    await forums.markForumAreaRead(tag(A, 'k1'), tag(A, 'g1'));
    expect(calls[2]?.body).toEqual({ groupId: 'g1' });
    expect(await forums.locatePost(tag(A, 'm41'))).toEqual({ threadId: tag(A, 't1'), channelId: tag(A, 'c1'), postNumber: 41, page: 3 });
  });

  it('treats the base group of a community as the community-wide forums', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /communities/k1/forums/read': undefined } });
    await createForums(api).markForumAreaRead(tag(A, 'k1'), `${tag(A, 'k1')}#community`);
    expect(calls[0]?.body).toEqual({ groupId: null });
  });

  it('refuses a community id that names no server before asking', async () => {
    const { api, calls } = fakeApi({ [A]: {} });
    await expect(createForums(api).getForumSummaries('k1')).rejects.toMatchObject({ code: 'invalid_id' });
    expect(calls).toHaveLength(0);
  });

  it('says the answer was unexpected when the board is not an object of forums', async () => {
    const { api } = fakeApi({ [A]: { 'GET /communities/k1/forums': [] } });
    await expect(createForums(api).getForumSummaries(tag(A, 'k1'))).rejects.toMatchObject({ code: 'invalid_response' });
  });
});
