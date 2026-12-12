import { describe, expect, it, vi } from 'vitest';
import { createCollaboration } from './collaboration';
import { fakeApi, page } from './fakeApi.testutil';
import { ApiError } from './client';
import { tag } from './scopedId';

const A = 'https://a.example';
const B = 'https://b.example';
const wirePoll = (id: string, extra: object = {}) => ({
  id, channelId: 'p1', authorId: 'u1', question: 'Map?', options: [{ label: 'Everon', votes: 3 }, { label: 'Arland', votes: 1 }],
  totalVotes: 4, myVote: 0, closesAt: null, closed: false, createdAt: '2026-12-12T10:00:00Z', ...extra,
});
const wireTask = (id: string, extra: object = {}) => ({
  id, channelId: 'l1', creatorId: 'u1', assigneeId: 'u2', title: 'Restock', due: '2030-01-10', priority: 'high',
  done: false, doneAt: null, createdAt: '2026-12-12T10:00:00Z', updatedAt: '2026-12-12T10:00:00Z', ...extra,
});
const wireForm = (extra: object = {}) => ({
  id: 'f1', channelId: 'f1', title: 'Apply', description: '', kind: 'application',
  fields: [{ id: 'name', label: 'Name', kind: 'text', required: true }], myResponse: null, myStatus: null, responseCount: 0,
  updatedAt: '2026-12-12T10:00:00Z', ...extra,
});

describe('live polls', () => {
  it('lists polls across pages with tagged ids and the server counts', async () => {
    let n = 0;
    const { api } = fakeApi({ [A]: { 'GET /channels/p1/polls': () => (n++ === 0 ? { items: [wirePoll('x1')], nextCursor: 'c2' } : page([wirePoll('x2', { authorId: null })])) } });
    const polls = await createCollaboration(api).listPolls(tag(A, 'p1'));
    expect(polls.map((p) => [p.id, p.channelId, p.authorId, p.totalVotes, p.myVote])).toEqual([[tag(A, 'x1'), tag(A, 'p1'), tag(A, 'u1'), 4, 0], [tag(A, 'x2'), tag(A, 'p1'), null, 4, 0]]);
  });

  it('creates, votes (and withdraws), closes and deletes on the poll server', async () => {
    const { api, calls } = fakeApi({ [A]: {
      'POST /channels/p1/polls': wirePoll('x1'), 'PUT /polls/x1/vote': wirePoll('x1', { myVote: null }),
      'POST /polls/x1/close': wirePoll('x1', { closed: true }), 'DELETE /polls/x1': undefined,
    } });
    const c = createCollaboration(api);
    await c.createPoll(tag(A, 'p1'), { question: 'Map?', options: ['Everon', 'Arland'] });
    expect(calls[0]?.body).toEqual({ question: 'Map?', options: ['Everon', 'Arland'] });
    expect((await c.vote(tag(A, 'x1'), null)).myVote).toBeNull();
    expect(calls[1]?.body).toEqual({ option: null });
    expect((await c.closePoll(tag(A, 'x1'))).closed).toBe(true);
    await c.deletePoll(tag(A, 'x1'));
    expect(calls[3]).toMatchObject({ method: 'DELETE', path: '/polls/x1' });
  });
});

describe('live tasks', () => {
  it('lists a channel list with tagged people', async () => {
    const { api } = fakeApi({ [A]: { 'GET /channels/l1/tasks': { items: [wireTask('t1')] } } });
    const [t] = await createCollaboration(api).listTasks(tag(A, 'l1'));
    expect([t?.id, t?.channelId, t?.creatorId, t?.assigneeId, t?.due]).toEqual([tag(A, 't1'), tag(A, 'l1'), tag(A, 'u1'), tag(A, 'u2'), '2030-01-10']);
  });

  it('merges my tasks from every server and names a server that did not answer', async () => {
    const onLeftOut = vi.fn();
    const { api } = fakeApi({ [A]: { 'GET /tasks': { items: [wireTask('t1', { channelId: null })] } }, [B]: null });
    const tasks = await createCollaboration(api, onLeftOut).listTasks(null);
    expect(tasks.map((t) => [t.id, t.channelId])).toEqual([[tag(A, 't1'), null]]);
    expect(onLeftOut).toHaveBeenCalledWith('tasks', [B]);
  });

  it('adds a personal task on the chosen server and a list task on its channel server', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /channels/l1/tasks': wireTask('t1') }, [B]: { 'POST /tasks': wireTask('t2', { channelId: null }) } });
    const c = createCollaboration(api);
    await c.createTask(tag(A, 'l1'), { title: 'Restock', assigneeId: tag(A, 'u2'), due: '2030-01-10', priority: 'high' });
    expect(calls[0]?.body).toEqual({ title: 'Restock', assigneeId: 'u2', due: '2030-01-10', priority: 'high' });
    expect((await c.createTask(null, { title: 'Mine' }, B)).id).toBe(tag(B, 't2'));
    expect(calls[1]).toMatchObject({ origin: B, path: '/tasks', body: { title: 'Mine' } });
  });

  it('changes and deletes a task; an assignee from another server is refused', async () => {
    const { api, calls } = fakeApi({ [A]: { 'PATCH /tasks/t1': wireTask('t1', { done: true }), 'DELETE /tasks/t1': undefined } });
    const c = createCollaboration(api);
    expect((await c.updateTask(tag(A, 't1'), { done: true, assigneeId: null })).done).toBe(true);
    expect(calls[0]?.body).toEqual({ done: true, assigneeId: null });
    await expect(c.updateTask(tag(A, 't1'), { assigneeId: tag(B, 'u9') })).rejects.toMatchObject({ code: 'invalid_id' });
    await c.deleteTask(tag(A, 't1'));
    expect(calls[1]).toMatchObject({ method: 'DELETE', path: '/tasks/t1' });
  });
});

describe('live forms', () => {
  it('says there is no form yet rather than failing', async () => {
    const { api } = fakeApi({ [A]: { 'GET /channels/f1/form': () => { throw new ApiError('not_found', 'No form', 404); } } });
    expect(await createCollaboration(api).getForm(tag(A, 'f1'))).toBeNull();
  });

  it('saves, answers, lists responses and decides', async () => {
    const response = { id: 'r1', channelId: 'f1', userId: 'u2', fields: wireForm().fields, answers: { name: 'Bob' }, status: 'pending', reviewerId: null, reviewedAt: null, createdAt: '2026-12-12T10:00:00Z', updatedAt: '2026-12-12T10:00:00Z' };
    const { api, calls } = fakeApi({ [A]: {
      'PUT /channels/f1/form': wireForm(), 'POST /channels/f1/form/responses': wireForm({ myResponse: { name: 'Bob' }, myStatus: 'pending' }),
      'GET /channels/f1/form/responses': page([response]), 'POST /form-responses/r1/approve': undefined,
    } });
    const c = createCollaboration(api);
    const form = await c.saveForm(tag(A, 'f1'), { title: 'Apply', description: '', fields: wireForm().fields as never });
    expect(form.id).toBe(tag(A, 'f1'));
    expect((await c.submitForm(tag(A, 'f1'), { name: 'Bob' })).myStatus).toBe('pending');
    expect(calls[1]?.body).toEqual({ answers: { name: 'Bob' } });
    const [r] = await c.listResponses(tag(A, 'f1'));
    expect([r?.id, r?.userId, r?.status]).toEqual([tag(A, 'r1'), tag(A, 'u2'), 'pending']);
    await c.decideResponse(tag(A, 'r1'), 'approve');
    expect(calls[3]).toMatchObject({ method: 'POST', path: '/form-responses/r1/approve' });
  });
});
