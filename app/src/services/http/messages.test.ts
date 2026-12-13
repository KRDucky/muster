import { describe, expect, it } from 'vitest';
import { createMessaging } from './messages';
import { fakeApi, wireMessage as wire } from './fakeApi.testutil';
import { tag } from './scopedId';

const A = 'https://a.example';
const B = 'https://b.example';

describe('live messaging', () => {
  it('maps a message and tags every id with its server', async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/c1/messages': { items: [wire('m2', { replyToId: 'm1' })], nextCursor: 'cur2' } } });
    const page = await createMessaging(api).listMessages(tag(A, 'c1'));
    expect(calls[0]?.settings.query?.get('limit')).toBe('50');
    expect(page.nextCursor).toBe('cur2');
    const m = page.items[0]!;
    expect([m.id, m.channelId, m.authorId, m.replyToId]).toEqual([tag(A, 'm2'), tag(A, 'c1'), tag(A, 'u1'), tag(A, 'm1')]);
    expect(m.reactions).toEqual([{ emoji: '🔥', count: 2, byMe: true }]);
  });

  it('maps attachments and the forum thread, tagged with the server', async () => {
    const att = { id: 'f1', name: 'shot.png', sizeBytes: 108, kind: 'image', url: '/api/v1/files/f1' };
    const { api } = fakeApi({ [A]: { 'GET /channels/c1/messages': { items: [wire('m1', { attachments: [att], threadId: 't1' })], nextCursor: null } } });
    const m = (await createMessaging(api).listMessages(tag(A, 'c1'))).items[0]!;
    expect(m.attachments).toEqual([{ ...att, id: tag(A, 'f1') }]);
    expect(m.threadId).toBe(tag(A, 't1'));
  });

  it('sends attachments by their server ids and refuses files from another server', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /channels/c1/messages': wire('m1') } });
    await createMessaging(api).send(tag(A, 'c1'), '', { attachmentIds: [tag(A, 'f1'), tag(A, 'f2')] });
    expect(calls[0]?.body).toMatchObject({ body: '', attachmentIds: ['f1', 'f2'] });
    await expect(createMessaging(api).send(tag(A, 'c1'), '', { attachmentIds: [tag(B, 'f9')] })).rejects.toMatchObject({ code: 'invalid_id' });
  });

  it('passes the cursor for older messages', async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/c1/messages': { items: [], nextCursor: null } } });
    await createMessaging(api).listMessages(tag(A, 'c1'), 'cur2');
    expect(calls[0]?.settings.query?.get('cursor')).toBe('cur2');
  });

  it('names webhook, automation and deleted authors', async () => {
    const { api } = fakeApi({ [A]: { 'GET /channels/c1/messages': { items: [
      wire('m1', { authorId: null, webhook: { id: null, name: 'CI bot' } }),
      wire('m2', { authorId: null, automation: { id: 'a1', name: 'Greeter' } }),
      wire('m3', { authorId: null }),
    ], nextCursor: null } } });
    const [hook, auto, gone] = (await createMessaging(api).listMessages(tag(A, 'c1'))).items;
    expect([hook?.authorId, hook?.authorName]).toEqual([null, 'CI bot']);
    expect(auto?.authorName).toBe('Greeter');
    expect([gone?.authorId, gone?.authorName]).toEqual([null, undefined]);
  });

  it('refuses a message with a bad shape', async () => {
    const { api } = fakeApi({ [A]: { 'GET /channels/c1/messages': { items: [wire('m1', { reactions: 'x' })], nextCursor: null } } });
    await expect(createMessaging(api).listMessages(tag(A, 'c1'))).rejects.toMatchObject({ code: 'invalid_response' });
  });

  it('sends with markup, reply and an idempotency key', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /channels/c1/messages': wire('m9') } });
    const m = await createMessaging(api).send(tag(A, 'c1'), 'hi', { replyToId: tag(A, 'm0'), markup: 'bbcode' });
    expect(calls[0]?.body).toEqual({ body: 'hi', markup: 'bbcode', replyToId: 'm0' });
    expect(calls[0]?.settings.idempotencyKey).toMatch(/\w{8,}/);
    expect(m.id).toBe(tag(A, 'm9'));
  });

  it('sends the caller\'s idempotency key, so a resend of the same message is the same send', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /channels/c1/messages': wire('m9') } });
    await createMessaging(api).send(tag(A, 'c1'), 'hi', { idempotencyKey: 'draft-key-1' });
    await createMessaging(api).send(tag(A, 'c1'), 'hi', { idempotencyKey: 'draft-key-1' });
    expect(calls.map((c) => c.settings.idempotencyKey)).toEqual(['draft-key-1', 'draft-key-1']);
    expect(calls[0]?.body).toEqual({ body: 'hi', markup: 'markdown' });
  });

  it('refuses a reply on another server', async () => {
    const { api, calls } = fakeApi({ [A]: {}, [B]: {} });
    await expect(createMessaging(api).send(tag(A, 'c1'), 'hi', { replyToId: tag(B, 'm0') })).rejects.toMatchObject({ code: 'invalid_id' });
    expect(calls).toHaveLength(0);
  });

  it('adds a reaction with PUT and removes it with DELETE, emoji encoded', async () => {
    const path = `/messages/m1/reactions/${encodeURIComponent('👨‍👩‍👧')}`;
    const { api, calls } = fakeApi({ [A]: { [`PUT ${path}`]: wire('m1'), [`DELETE ${path}`]: wire('m1') } });
    const messaging = createMessaging(api);
    await messaging.setReaction(tag(A, 'm1'), '👨‍👩‍👧', true);
    await messaging.setReaction(tag(A, 'm1'), '👨‍👩‍👧', false);
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([`PUT ${path}`, `DELETE ${path}`]);
  });

  it('edits, deletes and pins', async () => {
    const { api, calls } = fakeApi({ [A]: { 'PATCH /messages/m1': wire('m1'), 'DELETE /messages/m1': undefined, 'PUT /messages/m1/pin': wire('m1', { pinned: true }) } });
    const messaging = createMessaging(api);
    await messaging.edit(tag(A, 'm1'), 'new');
    await messaging.remove(tag(A, 'm1'));
    expect((await messaging.setPinned(tag(A, 'm1'), true)).pinned).toBe(true);
    expect(calls.map((c) => [c.method, c.path, c.body])).toEqual([
      ['PATCH', '/messages/m1', { body: 'new' }], ['DELETE', '/messages/m1', undefined], ['PUT', '/messages/m1/pin', { pinned: true }],
    ]);
  });

  it('searches the first page of matches', async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/c1/messages/search': { items: [wire('m4')], nextCursor: 'x' } } });
    const found = await createMessaging(api).search(tag(A, 'c1'), ' ops ');
    expect(calls[0]?.settings.query?.get('q')).toBe('ops');
    expect(calls[0]?.settings.query?.get('limit')).toBe('50');
    expect(found.map((m) => m.id)).toEqual([tag(A, 'm4')]);
  });

  it('says it is typing', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /channels/c1/typing': undefined } });
    await createMessaging(api).typing(tag(A, 'c1'));
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual(['POST /channels/c1/typing']);
  });
});
