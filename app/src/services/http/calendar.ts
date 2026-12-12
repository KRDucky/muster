import type { CalendarEvent, MyRsvp, Recurrence } from '@/types/models';
import type { CalendarService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { acrossServers } from './acrossServers';
import { sameServer } from './messages';
import { tag, tagOrNull, untag } from './scopedId';

const isRec = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null;
const str = (v: unknown): v is string => typeof v === 'string';
const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const strOrNull = (v: unknown): v is string | null => v === null || str(v);
const numOrNull = (v: unknown): v is number | null => v === null || num(v);
const unexpected = () => new ApiError('invalid_response', 'The server sent an unexpected answer.');
const FREQUENCIES = new Set(['daily', 'weekly', 'monthly']);
const ANSWERS = new Set(['going', 'waitlisted', 'maybe', 'declined']);

function toRecurrence(w: unknown): Recurrence {
  if (w === null || w === undefined) return null;
  if (!isRec(w) || !str(w.frequency) || !FREQUENCIES.has(w.frequency) || !num(w.interval) || !strOrNull(w.until ?? null) || !numOrNull(w.count ?? null)) throw unexpected();
  return { frequency: w.frequency as 'daily' | 'weekly' | 'monthly', interval: w.interval, until: (w.until as string | null | undefined) ?? null, count: (w.count as number | null | undefined) ?? null };
}

const toMyRsvp = (v: unknown): MyRsvp => {
  if (v === null || v === undefined) return null;
  if (!str(v) || !ANSWERS.has(v)) throw unexpected();
  return v as MyRsvp;
};

function toOccurrence(origin: string, w: unknown): CalendarEvent {
  if (!isRec(w) || !str(w.id) || !strOrNull(w.channelId) || !strOrNull(w.communityId) || !strOrNull(w.hostId) || !str(w.title)
    || !str(w.description) || !str(w.location) || !str(w.start) || !num(w.durationMinutes) || !str(w.timeZone) || !numOrNull(w.participantLimit)
    || !str(w.occurrenceStart) || !str(w.occurrenceEnd) || !num(w.goingCount) || !num(w.maybeCount) || !num(w.waitlistCount)
    || !numOrNull(w.myWaitlistPosition ?? null)) throw unexpected();
  return {
    id: tag(origin, w.id), channelId: tagOrNull(origin, w.channelId), communityId: tagOrNull(origin, w.communityId), hostId: tagOrNull(origin, w.hostId),
    title: w.title, description: w.description, location: w.location, start: w.start, durationMinutes: w.durationMinutes, timeZone: w.timeZone,
    recurrence: toRecurrence(w.recurrence), participantLimit: w.participantLimit, occurrenceStart: w.occurrenceStart, occurrenceEnd: w.occurrenceEnd,
    goingCount: w.goingCount, maybeCount: w.maybeCount, waitlistCount: w.waitlistCount, myRsvp: toMyRsvp(w.myRsvp),
    myWaitlistPosition: (w.myWaitlistPosition as number | null | undefined) ?? null,
  };
}

const ids = (origin: string, v: unknown): string[] => {
  if (!Array.isArray(v) || !v.every(str)) throw unexpected();
  return v.map((id) => tag(origin, id));
};

/** Calendar channels, personal events and scheduling availability over HTTP; every id names its server. */
export function createCalendar(api: ServerApi, onLeftOut: (list: string, origins: string[]) => void = () => {}): CalendarService {
  const listOn = async (origin: string, range: { from: string; to: string }, channel?: string) => {
    const query = new URLSearchParams({ from: range.from, to: range.to });
    if (channel) query.set('channel', channel);
    const w = await api.call(origin, '/events', { query });
    if (!isRec(w) || !Array.isArray(w.items)) throw unexpected();
    return w.items.map((o) => toOccurrence(origin, o));
  };
  return {
    async listEvents(range, channelId) {
      if (channelId) {
        const { origin, id } = untag(channelId);
        return listOn(origin, range, id);
      }
      const down = api.unreachable();
      const all = await acrossServers(api.signedIn(), (origin) => listOn(origin, range), (failed) => onLeftOut('events', [...down, ...failed]));
      return all.sort((a, b) => Date.parse(a.occurrenceStart) - Date.parse(b.occurrenceStart));
    },
    async createEvent(target, input) {
      if ('channelId' in target) {
        const { origin, id } = untag(target.channelId);
        await api.call(origin, `/channels/${id}/events`, { method: 'POST', body: input });
      } else {
        await api.call(target.serverId, '/events', { method: 'POST', body: input });
      }
    },
    async updateEvent(eventId, patch) {
      const { origin, id } = untag(eventId);
      await api.call(origin, `/events/${id}`, { method: 'PATCH', body: patch });
    },
    async deleteEvent(eventId) {
      const { origin, id } = untag(eventId);
      await api.call(origin, `/events/${id}`, { method: 'DELETE' });
    },
    async setRsvp(eventId, occurrence, status) {
      const { origin, id } = untag(eventId);
      const w = await api.call(origin, `/events/${id}/rsvp`, { method: 'PUT', body: { occurrence, status } });
      if (!isRec(w) || !numOrNull(w.myWaitlistPosition ?? null)) throw unexpected();
      return { myRsvp: toMyRsvp(w.myRsvp), myWaitlistPosition: (w.myWaitlistPosition as number | null | undefined) ?? null };
    },
    async listRsvps(eventId, occurrence) {
      const { origin, id } = untag(eventId);
      const w = await api.call(origin, `/events/${id}/rsvps`, { query: new URLSearchParams({ occurrence }) });
      if (!isRec(w)) throw unexpected();
      return { going: ids(origin, w.going), waitlist: ids(origin, w.waitlist), maybe: ids(origin, w.maybe), declined: ids(origin, w.declined) };
    },
    async listAttendance(eventId, occurrence) {
      const { origin, id } = untag(eventId);
      const w = await api.call(origin, `/events/${id}/attendance`, { query: new URLSearchParams({ occurrence }) });
      if (!isRec(w)) throw unexpected();
      return ids(origin, w.userIds);
    },
    async setAttendance(eventId, occurrence, userId, attended) {
      const { origin, id } = untag(eventId);
      const user = sameServer(origin, userId);
      await api.call(origin, `/events/${id}/attendance`, { method: 'PUT', body: { occurrence, userId: user, attended } });
    },
    async exportIcs(eventIds) {
      const first = eventIds[0];
      if (!first) throw new ApiError('invalid_id', 'Choose events to export.');
      const origin = untag(first).origin;
      const local = eventIds.map((e) => sameServer(origin, e));
      const blob = await api.call<Blob>(origin, '/events.ics', { query: new URLSearchParams({ ids: local.join(',') }), as: 'blob' });
      return blob.text();
    },
    async getAvailability(channelId, from, to) {
      const { origin, id } = untag(channelId);
      const w = await api.call(origin, `/channels/${id}/availability`, { query: new URLSearchParams({ from, to }) });
      if (!isRec(w) || !num(w.memberCount) || !Array.isArray(w.slots)) throw unexpected();
      return {
        memberCount: w.memberCount,
        slots: w.slots.map((s) => {
          if (!isRec(s) || !str(s.hour) || !num(s.availableCount) || typeof s.mine !== 'boolean') throw unexpected();
          return { hour: s.hour, availableCount: s.availableCount, mine: s.mine };
        }),
      };
    },
    async setAvailability(channelId, hours, available) {
      const { origin, id } = untag(channelId);
      await api.call(origin, `/channels/${id}/availability`, { method: 'PUT', body: { hours, available } });
    },
  };
}
