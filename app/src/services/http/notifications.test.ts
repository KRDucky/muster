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
    expect(posts).toEqual([[A, 100, true], [A, 50, true], [B, 1, true]]);
    expect((calls[2]!.body as { ids: string[] }).ids).toEqual(['b1']);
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
