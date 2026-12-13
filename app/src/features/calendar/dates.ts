import type { CalendarEvent, EventInput } from '@/types/models';

/** Pure date helpers (unit-tested). A time zone is an IANA name, or `local` for this device's. */

export function monthGrid(cursor: Date): { date: Date; inMonth: boolean }[] {
  const first = new Date(cursor.getFullYear(), cursor.getMonth(), 1);
  const lead = (first.getDay() + 6) % 7; // Monday-first
  const daysInMonth = new Date(cursor.getFullYear(), cursor.getMonth() + 1, 0).getDate();
  const cells = Math.ceil((lead + daysInMonth) / 7) * 7;
  return Array.from({ length: cells }, (_, i) => {
    const date = new Date(cursor.getFullYear(), cursor.getMonth(), i - lead + 1);
    return { date, inMonth: date.getMonth() === cursor.getMonth() };
  });
}

const zoneOpt = (tz: string) => (tz === 'local' ? {} : { timeZone: tz });
const pad = (n: number) => String(n).padStart(2, '0');

/** Wall-clock parts of an instant in a zone. */
function parts(iso: string | number, tz: string) {
  const f = new Intl.DateTimeFormat('en-US', { ...zoneOpt(tz), hourCycle: 'h23', year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' });
  const p = Object.fromEntries(f.formatToParts(new Date(iso)).map((x) => [x.type, x.value]));
  return { y: Number(p.year), mo: Number(p.month), d: Number(p.day), h: Number(p.hour) % 24, mi: Number(p.minute), s: Number(p.second) };
}

/** `YYYY-MM-DD` of an instant in a zone. */
export const dayKey = (iso: string, tz: string) => { const p = parts(iso, tz); return `${p.y}-${pad(p.mo)}-${pad(p.d)}`; };
/** `YYYY-MM-DD` of a calendar cell (a local Date standing for a day). */
const cellKey = (day: Date) => `${day.getFullYear()}-${pad(day.getMonth() + 1)}-${pad(day.getDate())}`;

/** Occurrences starting on `day` as seen in `tz`, in start order. Positions come from the server's `occurrenceStart`. */
export function occurrencesOn<T extends Pick<CalendarEvent, 'occurrenceStart'>>(events: T[], day: Date, tz: string): T[] {
  const key = cellKey(day);
  return events.filter((e) => dayKey(e.occurrenceStart, tz) === key).sort((a, b) => a.occurrenceStart.localeCompare(b.occurrenceStart));
}

/** Monday-first days of the week containing `cursor`, or just `cursor` for the day view. */
export function rangeDays(cursor: Date, view: 'week' | 'day'): Date[] {
  if (view === 'day') return [new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate())];
  const monday = new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate() - ((cursor.getDay() + 6) % 7));
  return Array.from({ length: 7 }, (_, i) => new Date(monday.getFullYear(), monday.getMonth(), monday.getDate() + i));
}

export const AGENDA_DAYS = 21;

/** The window to ask the server for a view, a day wider on each side so any display zone is covered. */
export function rangeFor(view: 'month' | 'week' | 'day' | 'agenda', cursor: Date): { from: string; to: string } {
  let first: Date; let last: Date;
  if (view === 'month') { const g = monthGrid(cursor); first = g[0]!.date; last = g[g.length - 1]!.date; }
  else if (view === 'agenda') { first = new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate()); last = new Date(first.getFullYear(), first.getMonth(), first.getDate() + AGENDA_DAYS - 1); }
  else { const d = rangeDays(cursor, view); first = d[0]!; last = d[d.length - 1]!; }
  const from = new Date(first.getFullYear(), first.getMonth(), first.getDate() - 1);
  const to = new Date(last.getFullYear(), last.getMonth(), last.getDate() + 2);
  return { from: from.toISOString(), to: to.toISOString() };
}

/** Position of an occurrence in a 24 h column in `tz`, in fractions of the day (clipped at midnight). */
export function dayOffsets(e: Pick<CalendarEvent, 'occurrenceStart' | 'durationMinutes'>, tz: string): { top: number; height: number } {
  const p = parts(e.occurrenceStart, tz);
  const minutes = p.h * 60 + p.mi;
  const end = Math.min(24 * 60, minutes + e.durationMinutes);
  return { top: minutes / 1440, height: Math.max(15, end - minutes) / 1440 };
}

const DAY_MS = 864e5;
/** Offset of `tz` from UTC at an instant, in ms. */
const offsetAt = (ms: number, tz: string) => { const p = parts(ms, tz); return Date.UTC(p.y, p.mo - 1, p.d, p.h, p.mi, p.s) - Math.floor(ms / 1000) * 1000; };

/** The instant a `datetime-local` value (`YYYY-MM-DDTHH:mm`) names in `tz`, as an ISO string; '' if it is not one. */
export function fromZonedInput(value: string, tz: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})$/.exec(value);
  if (!m) return '';
  const wall = Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]), Number(m[4]), Number(m[5]));
  // One rule at a clock change: a wall time the clocks repeat is the earlier instant (the offset before the
  // change); one they skip moves forward by the gap (02:30 on a spring-forward night is 03:30).
  const before = offsetAt(wall - DAY_MS, tz);
  const after = offsetAt(wall + DAY_MS, tz);
  const fits = [before, after].map((o) => wall - o).filter((ms) => offsetAt(ms, tz) === wall - ms);
  return new Date(fits.length ? Math.min(...fits) : wall - before).toISOString();
}

/** A `datetime-local` value for an instant, as the wall clock in `tz` shows it. */
export const toZonedInput = (iso: string, tz: string) => { const p = parts(iso, tz); return `${p.y}-${pad(p.mo)}-${pad(p.d)}T${pad(p.h)}:${pad(p.mi)}`; };

/** This device's IANA time zone. */
export const myTimeZone = () => Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
/** Time zones offered in pickers after mine: one list, so the calendar and the event editor agree. */
export const COMMON_ZONES = ['UTC', 'America/New_York', 'America/Chicago', 'America/Denver', 'America/Los_Angeles', 'Europe/London', 'Europe/Berlin', 'Europe/Moscow', 'Asia/Tokyo', 'Australia/Sydney'];

type Checked = Pick<EventInput, 'title' | 'start' | 'durationMinutes' | 'participantLimit'>;
/** Field errors for the event editor against the server's limits. Empty object = valid; the server checks again. */
export function validateEventInput(e: Checked): Partial<Record<keyof Checked, string>> {
  const out: Partial<Record<keyof Checked, string>> = {};
  if (!e.title.trim()) out.title = 'Give the event a title.';
  else if (e.title.length > 200 || /[\r\n]/.test(e.title)) out.title = 'Use one line of at most 200 characters.';
  if (Number.isNaN(Date.parse(e.start))) out.start = 'Choose a start date and time.';
  if (!Number.isInteger(e.durationMinutes) || e.durationMinutes < 1 || e.durationMinutes > 10080) out.durationMinutes = 'Events last from 1 minute to 7 days.';
  if (e.participantLimit !== null && (!Number.isInteger(e.participantLimit) || e.participantLimit < 1 || e.participantLimit > 10000)) out.participantLimit = 'Use a whole number from 1 to 10000, or leave empty for no limit.';
  return out;
}
