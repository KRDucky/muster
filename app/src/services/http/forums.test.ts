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

  it("reads a community's forum summaries, tagging every id", async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /communities/k1/forums': [
      { channelId: 'c1', archived: false, threadCount: 2, postCount: 4, lastActivityAt: '2026-12-12T10:00:00Z', latestThread: { id: 't1', title: 'Loadouts', authorId: null, lastActivityAt: '2026-12-12T10:00:00Z' } },
      { channelId: 'c2', archived: true, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null },
    ] } });
    const list = await createForums(api).getForumSummaries(tag(A, 'k1'));
    expect(calls).toHaveLength(1);
    expect(list).toEqual([
      { channelId: tag(A, 'c1'), archived: false, threadCount: 2, postCount: 4, lastActivityAt: '2026-12-12T10:00:00Z', latestThread: { id: tag(A, 't1'), title: 'Loadouts', authorId: null, lastActivityAt: '2026-12-12T10:00:00Z' } },
      { channelId: tag(A, 'c2'), archived: true, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null },
    ]);
  });

  it('refuses a community id that names no server before asking', async () => {
    const { api, calls } = fakeApi({ [A]: {} });
    await expect(createForums(api).getForumSummaries('k1')).rejects.toMatchObject({ code: 'invalid_id' });
    expect(calls).toHaveLength(0);
  });

  it('says the answer was unexpected when the summaries are not a list', async () => {
    const { api } = fakeApi({ [A]: { 'GET /communities/k1/forums': { items: [] } } });
    await expect(createForums(api).getForumSummaries(tag(A, 'k1'))).rejects.toMatchObject({ code: 'invalid_response' });
  });
});
