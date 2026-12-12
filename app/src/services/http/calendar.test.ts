import { describe, expect, it, vi } from 'vitest';
import { createCalendar } from './calendar';
import { fakeApi } from './fakeApi.testutil';
import { tag } from './scopedId';

const A = 'https://a.example';
const B = 'https://b.example';
const weekly = { frequency: 'weekly', interval: 1, until: null, count: null };
const wireOcc = (id: string, extra: object = {}) => ({
  id, channelId: 'cal1', communityId: 'k1', hostId: 'u1', title: 'CQB training', description: '', location: 'Platoon Net',
  start: '2026-10-24T00:00:00Z', durationMinutes: 120, timeZone: 'America/Chicago', recurrence: weekly, participantLimit: 16,
  createdAt: '2026-10-01T00:00:00Z', updatedAt: '2026-10-01T00:00:00Z',
  occurrenceStart: '2026-11-07T01:00:00Z', occurrenceEnd: '2026-11-07T03:00:00Z', goingCount: 3, maybeCount: 1, waitlistCount: 2,
  myRsvp: 'waitlisted', myWaitlistPosition: 2, ...extra,
});
const range = { from: '2026-11-01T00:00:00Z', to: '2026-12-01T00:00:00Z' };

describe('live calendar', () => {
  it('lists occurrences from every signed-in server, tagged, and names a server that did not answer', async () => {
    const onLeftOut = vi.fn();
    const { api, calls } = fakeApi({ [A]: { 'GET /events': { items: [wireOcc('e1'), wireOcc('e2', { channelId: null, communityId: null, hostId: null, recurrence: null })], truncated: false } }, [B]: null });
    const events = await createCalendar(api, onLeftOut).listEvents(range);
    expect(calls[0]?.settings.query?.toString()).toBe('from=2026-11-01T00%3A00%3A00Z&to=2026-12-01T00%3A00%3A00Z');
    const [e1, e2] = events;
    expect([e1?.id, e1?.channelId, e1?.communityId, e1?.hostId, e1?.timeZone, e1?.occurrenceStart, e1?.myRsvp, e1?.myWaitlistPosition, e1?.waitlistCount])
      .toEqual([tag(A, 'e1'), tag(A, 'cal1'), tag(A, 'k1'), tag(A, 'u1'), 'America/Chicago', '2026-11-07T01:00:00Z', 'waitlisted', 2, 2]);
    expect(e1?.recurrence).toEqual(weekly);
    expect([e2?.channelId, e2?.communityId, e2?.hostId, e2?.recurrence]).toEqual([null, null, null, null]);
    expect(onLeftOut).toHaveBeenCalledWith('events', [B]);
  });

  it("asks one calendar channel's server only", async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /events': { items: [], truncated: false } }, [B]: { 'GET /events': { items: [], truncated: false } } });
    await createCalendar(api).listEvents(range, tag(A, 'cal1'));
    expect(calls).toHaveLength(1);
    expect(calls[0]?.settings.query?.get('channel')).toBe('cal1');
  });

  it('creates in a calendar channel or as a personal event on a server', async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /channels/cal1/events': {} }, [B]: { 'POST /events': {} } });
    const c = createCalendar(api);
    const input = { title: 'Op', description: '', location: '', start: '2026-12-20T01:00:00.000Z', durationMinutes: 90, timeZone: 'America/Chicago', recurrence: { frequency: 'weekly' as const, interval: 2, until: '2027-02-01T00:00:00.000Z', count: null }, participantLimit: 8 };
    await c.createEvent({ channelId: tag(A, 'cal1') }, input);
    expect(calls[0]?.body).toEqual(input);
    await c.createEvent({ serverId: B }, { ...input, recurrence: null, participantLimit: null });
    expect(calls[1]).toMatchObject({ origin: B, path: '/events', method: 'POST' });
  });

  it('changes and deletes on the event server', async () => {
    const { api, calls } = fakeApi({ [A]: { 'PATCH /events/e1': {}, 'DELETE /events/e1': undefined } });
    const c = createCalendar(api);
    await c.updateEvent(tag(A, 'e1'), { recurrence: null, participantLimit: null });
    expect(calls[0]?.body).toEqual({ recurrence: null, participantLimit: null });
    await c.deleteEvent(tag(A, 'e1'));
    expect(calls[1]).toMatchObject({ method: 'DELETE', path: '/events/e1' });
  });

  it('answers one occurrence and returns my place', async () => {
    const { api, calls } = fakeApi({ [A]: { 'PUT /events/e1/rsvp': { occurrence: '2026-11-07T01:00:00Z', myRsvp: 'waitlisted', myWaitlistPosition: 1 } } });
    expect(await createCalendar(api).setRsvp(tag(A, 'e1'), '2026-11-07T01:00:00Z', 'going')).toEqual({ myRsvp: 'waitlisted', myWaitlistPosition: 1 });
    expect(calls[0]?.body).toEqual({ occurrence: '2026-11-07T01:00:00Z', status: 'going' });
  });

  it('lists who answered and who attended, and marks attendance for members of the same server', async () => {
    const { api, calls } = fakeApi({ [A]: {
      'GET /events/e1/rsvps': { occurrence: 'o', going: ['u1'], waitlist: ['u2'], maybe: [], declined: ['u3'] },
      'GET /events/e1/attendance': { occurrence: 'o', userIds: ['u1'] }, 'PUT /events/e1/attendance': undefined,
    } });
    const c = createCalendar(api);
    expect(await c.listRsvps(tag(A, 'e1'), 'o')).toEqual({ going: [tag(A, 'u1')], waitlist: [tag(A, 'u2')], maybe: [], declined: [tag(A, 'u3')] });
    expect(calls[0]?.settings.query?.get('occurrence')).toBe('o');
    expect(await c.listAttendance(tag(A, 'e1'), 'o')).toEqual([tag(A, 'u1')]);
    await c.setAttendance(tag(A, 'e1'), 'o', tag(A, 'u2'), true);
    expect(calls[2]?.body).toEqual({ occurrence: 'o', userId: 'u2', attended: true });
    await expect(c.setAttendance(tag(A, 'e1'), 'o', tag(B, 'u2'), true)).rejects.toMatchObject({ code: 'invalid_id' });
  });

  it("exports one server's events and refuses a mix", async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /events.ics': new Blob(['BEGIN:VCALENDAR']) } });
    const c = createCalendar(api);
    expect(await c.exportIcs([tag(A, 'e1'), tag(A, 'e2')])).toBe('BEGIN:VCALENDAR');
    expect(calls[0]?.settings.query?.get('ids')).toBe('e1,e2');
    await expect(c.exportIcs([tag(A, 'e1'), tag(B, 'e9')])).rejects.toMatchObject({ code: 'invalid_id' });
  });

  it('reads and marks availability by UTC hour', async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/s1/availability': { memberCount: 12, slots: [{ hour: '2026-12-08T01:00:00Z', availableCount: 8, mine: true }] }, 'PUT /channels/s1/availability': undefined } });
    const c = createCalendar(api);
    expect(await c.getAvailability(tag(A, 's1'), '2026-12-07T00:00:00Z', '2026-12-14T00:00:00Z')).toEqual({ memberCount: 12, slots: [{ hour: '2026-12-08T01:00:00Z', availableCount: 8, mine: true }] });
    expect(calls[0]?.settings.query?.toString()).toBe('from=2026-12-07T00%3A00%3A00Z&to=2026-12-14T00%3A00%3A00Z');
    await c.setAvailability(tag(A, 's1'), ['2026-12-08T01:00:00Z'], false);
    expect(calls[1]?.body).toEqual({ hours: ['2026-12-08T01:00:00Z'], available: false });
  });
});
