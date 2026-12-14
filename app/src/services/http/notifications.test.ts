import { describe, expect, it, vi } from 'vitest';
import { createNotifications, toNotification } from './notifications';
import { tagEvent } from './realtime';
import { fakeApi, page } from './fakeApi.testutil';
import { tag } from './scopedId';

const A = 'https://a.example';
const B = 'https://b.example';
const wire = (id: string, createdAt: string, extra: object = {}) => ({
  id, kind: 'mention', title: 'Bob mentioned you in #general', body: 'hi @alice', createdAt, read: false, snoozedUntil: null,
  target: { channelId: 'c1', messageId: 'm1' }, ...extra,
});

describe('notifications', () => {
  it('merges notifications from every server, newest first', async () => {
    const { api } = fakeApi({
      [A]: { 'GET /notifications': page([wire('n2', '2026-12-11T10:00:00Z'), wire('n1', '2026-12-11T08:00:00Z')]) },
      [B]: { 'GET /notifications': page([wire('n9', '2026-12-11T09:00:00Z')]) },
    });
    const list = await createNotifications(api, vi.fn()).list();
    expect(list.map((n) => n.id)).toEqual([tag(A, 'n2'), tag(B, 'n9'), tag(A, 'n1')]);
  });

  it('orders by time, not by the text of the timestamp', async () => {
    const { api } = fakeApi({
      // 10:00:00.5Z is later than 10:00:00Z, though "." sorts before "Z"; an offset is a time too (09:30Z).
      [A]: { 'GET /notifications': page([wire('n1', '2026-12-11T10:00:00Z'), wire('n2', '2026-12-11T10:00:00.5Z')]) },
      [B]: { 'GET /notifications': page([wire('n3', '2026-12-11T10:30:00+01:00')]) },
    });
    const list = await createNotifications(api, vi.fn()).list();
    expect(list.map((n) => n.id)).toEqual([tag(A, 'n2'), tag(A, 'n1'), tag(B, 'n3')]);
  });

  it('reads one page per server for the bell, and every page when asked for all', async () => {
    const { api, calls } = fakeApi({
      [A]: { 'GET /notifications': (q: URLSearchParams) => (q.get('cursor') ? page([wire('n1', '2026-12-11T08:00:00Z')]) : { items: [wire('n2', '2026-12-11T10:00:00Z')], nextCursor: 'c2' }) },
    });
    const service = createNotifications(api, vi.fn());
    expect((await service.list()).map((n) => n.id)).toEqual([tag(A, 'n2')]);
    expect(calls).toHaveLength(1);
    expect((await service.list({ all: true })).map((n) => n.id)).toEqual([tag(A, 'n2'), tag(A, 'n1')]);
  });

  it('marks read on every server even when one fails, then says so', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /notifications/read': new Error('A is down') }, [B]: { 'POST /notifications/read': null } });
    await expect(createNotifications(api, vi.fn()).markRead([tag(A, 'a1'), tag(B, 'b1')], true)).rejects.toThrow('A is down');
    expect(calls.map((c) => c.origin)).toEqual([A, B]);
  });

  it('reports a server that failed', async () => {
    const onLeftOut = vi.fn();
    const { api } = fakeApi({ [A]: { 'GET /notifications': page([]) }, [B]: null });
    await createNotifications(api, onLeftOut).list();
    expect(onLeftOut).toHaveBeenCalledWith('notifications', [B]);
  });

  it('tags ids and target ids', () => {
    expect(toNotification(A, wire('n1', '2026-12-11T08:00:00Z', { kind: 'event', target: { channelId: 'c1', eventId: 'e1', occurrence: '2026-12-12T18:00:00Z' } }))).toEqual({
      id: tag(A, 'n1'), kind: 'event', title: 'Bob mentioned you in #general', body: 'hi @alice', createdAt: '2026-12-11T08:00:00Z',
      read: false, snoozedUntil: null, target: { channelId: tag(A, 'c1'), eventId: tag(A, 'e1'), occurrence: '2026-12-12T18:00:00Z' },
    });
    expect(toNotification(A, wire('n2', 'x', { kind: 'task', target: { channelId: 'c1', taskId: 't1' } }))?.target).toEqual({ channelId: tag(A, 'c1'), taskId: tag(A, 't1') });
  });

  it('drops unknown kinds and malformed items', () => {
    expect(toNotification(A, wire('n1', 'x', { kind: 'party' }))).toBeNull();
    expect(toNotification(A, wire('n1', 'x', { target: 'nope' }))).toBeNull();
    expect(toNotification(A, { id: 'n1' })).toBeNull();
  });

  it('marks read per server, at most 100 ids per request', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /notifications/read': null }, [B]: { 'POST /notifications/read': null } });
    const ids = [...Array.from({ length: 150 }, (_, i) => tag(A, `a${i}`)), tag(B, 'b1')];
    await createNotifications(api, vi.fn()).markRead(ids, true);
    const posts = calls.map((c) => [c.origin, (c.body as { ids: string[] }).ids.length, (c.body as { read: boolean }).read]);
    // Servers are asked side by side; each one's batches go in order.
    expect(posts.filter(([o]) => o === A)).toEqual([[A, 100, true], [A, 50, true]]);
    expect(posts.filter(([o]) => o === B)).toEqual([[B, 1, true]]);
    expect((calls.find((c) => c.origin === B)!.body as { ids: string[] }).ids).toEqual(['b1']);
  });

  it("snoozes on the notification's server", async () => {
    const { api, calls } = fakeApi({ [B]: { 'PUT /notifications/n9/snooze': null } });
    await createNotifications(api, vi.fn()).snooze(tag(B, 'n9'), '2026-12-11T12:00:00Z');
    expect(calls[0]).toMatchObject({ origin: B, method: 'PUT', path: '/notifications/n9/snooze', body: { until: '2026-12-11T12:00:00Z' } });
  });

  it('tags a live notification with the same mapper, and drops a bad one', () => {
    const event = tagEvent(A, { type: 'notification.created', notification: wire('n1', 'x') as never });
    expect(event).toMatchObject({ notification: { id: tag(A, 'n1'), target: { channelId: tag(A, 'c1'), messageId: tag(A, 'm1') } } });
    expect(tagEvent(A, { type: 'notification.created', notification: { id: 'n1', kind: 'party' } as never })).toBeNull();
  });
});
