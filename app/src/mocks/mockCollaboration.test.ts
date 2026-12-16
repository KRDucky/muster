import { describe, expect, it } from 'vitest';
import { ApiError } from '@/services/http/client';
import { createMockServices } from './mockServices';

/** The mock refuses what the server refuses (server/src/tasks.rs, polls.rs, forms.rs), in the same shape. */
describe('mock collaboration matches the server', () => {
  it('refuses a task title the server refuses, and a personal task for someone else', async () => {
    const { collaboration } = createMockServices();
    await expect(collaboration.createTask(null, { title: 'a\nb' })).rejects.toMatchObject({ status: 400, fields: { title: expect.any(String) } });
    await expect(collaboration.createTask(null, { title: 'x'.repeat(201) })).rejects.toBeInstanceOf(ApiError);
    await expect(collaboration.createTask(null, { title: 'Mine', assigneeId: 'rook' })).rejects.toMatchObject({ status: 400, fields: { assigneeId: expect.any(String) } });
    await expect(collaboration.createTask(null, { title: '  Mine  ' })).resolves.toMatchObject({ title: 'Mine' });
  });

  it('refuses a vote for an option the poll lacks, and any vote on a closed poll with 409', async () => {
    const { collaboration } = createMockServices();
    await expect(collaboration.vote('p1', 7)).rejects.toMatchObject({ status: 400, fields: { option: expect.any(String) } });
    await collaboration.closePoll('p1');
    await expect(collaboration.vote('p1', 0)).rejects.toMatchObject({ status: 409, code: 'conflict' });
  });

  it('lists every response to reviewers only', async () => {
    const { collaboration } = createMockServices();
    // An officer in Vanguard Collective may not manage channels in the mock (only owners).
    await expect(collaboration.listResponses('join-application')).rejects.toMatchObject({ status: 403 });
    await collaboration.saveForm('crew-chat', { title: 'Snacks', description: '', fields: [{ id: 'snack', label: 'Snack', kind: 'text', required: true }] });
    await collaboration.submitForm('crew-chat', { snack: 'Crisps' });
    const list = await collaboration.listResponses('crew-chat');
    expect(list.map((r) => r.answers)).toEqual([{ snack: 'Crisps' }]);
  });
});

describe('mock forums page and read like the server', () => {
  it('pages topics by 25 and reports the page count', async () => {
    const { collaboration } = createMockServices();
    await Promise.all(Array.from({ length: 30 }, (_, i) => collaboration.createThread('sc-forum', { title: `Topic ${i}`, tags: [], body: `Body ${i}` })));
    const first = await collaboration.listTopics('sc-forum', 1);
    expect(first.items).toHaveLength(25);
    expect(first).toMatchObject({ page: 1, pageCount: 2, total: 32 });
    expect((await collaboration.listTopics('sc-forum', 2)).items).toHaveLength(7);
  });

  it('numbers posts and clears unread when read up to the last post', async () => {
    const { collaboration } = createMockServices();
    const before = (await collaboration.listTopics('sc-forum', 1)).items.find((t) => t.id === 'f1');
    expect(before).toMatchObject({ unread: true, firstUnreadNumber: 1, lastPostNumber: 3 });
    const page = await collaboration.getTopicPage('f1', 1);
    expect(page.posts.map((p) => p.number)).toEqual([1, 2, 3]);
    await collaboration.markTopicRead('f1', 3);
    expect((await collaboration.listTopics('sc-forum', 1)).items.find((t) => t.id === 'f1')).toMatchObject({ unread: false, firstUnreadNumber: null });
    expect(await collaboration.locatePost('fp3')).toEqual({ threadId: 'f1', channelId: 'sc-forum', postNumber: 3, page: 1 });
  });

  it('filters topics by tag across pages and lists every tag', async () => {
    const { collaboration } = createMockServices();
    const bugs = await collaboration.listTopics('sc-forum', 1, 'Bug');
    expect(bugs.items.map((t) => t.id)).toEqual(['f3']);
    expect(bugs.total).toBe(1);
    expect(bugs.tags).toEqual(['Bug', 'Guide']);
  });
});
