import type { CalendarEvent, CalendarEventInput } from '@/types/models';

/** Pure date helpers (unit-tested). */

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

const sameDay = (a: Date, b: Date) => a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();

/** Events occurring on `day`, expanding weekly/monthly recurrence from the start date. */
export function expandOccurrences(events: CalendarEvent[], day: Date): CalendarEvent[] {
  return events.filter((e) => {
    const start = new Date(e.start);
    if (sameDay(start, day)) return true;
    if (day < start) return false;
    if (e.recurrence === 'weekly') return Math.round((new Date(day).setHours(0, 0, 0, 0) - new Date(start).setHours(0, 0, 0, 0)) / 864e5) % 7 === 0;
    if (e.recurrence === 'monthly') return day.getDate() === start.getDate();
    return false;
  }).sort((a, b) => a.start.localeCompare(b.start));
}

/** Monday-first days of the week containing `cursor`, or just `cursor` for the day view. */
export function rangeDays(cursor: Date, view: 'week' | 'day'): Date[] {
  if (view === 'day') return [new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate())];
  const monday = new Date(cursor.getFullYear(), cursor.getMonth(), cursor.getDate() - ((cursor.getDay() + 6) % 7));
  return Array.from({ length: 7 }, (_, i) => new Date(monday.getFullYear(), monday.getMonth(), monday.getDate() + i));
}

/** Position of an event in a 24 h column, in fractions of the day (clipped at midnight). Recurrences start at the same local time on every occurrence, so only the start time matters. */
export function dayOffsets(e: Pick<CalendarEvent, 'start' | 'durationMinutes'>): { top: number; height: number } {
  const start = new Date(e.start);
  const minutes = start.getHours() * 60 + start.getMinutes();
  const end = Math.min(24 * 60, minutes + e.durationMinutes);
  return { top: minutes / 1440, height: Math.max(15, end - minutes) / 1440 };
}

/** `<input type="datetime-local">` value in local time. */
export const toLocalInput = (iso: string) => { const d = new Date(iso); const p = (n: number) => String(n).padStart(2, '0'); return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`; };

/** Field errors for the event editor. Empty object = valid. The server validates again. */
export function validateEventInput(e: Pick<CalendarEventInput, 'title' | 'start' | 'durationMinutes' | 'participantLimit'>): Partial<Record<'title' | 'start' | 'durationMinutes' | 'participantLimit', string>> {
  const out: Partial<Record<'title' | 'start' | 'durationMinutes' | 'participantLimit', string>> = {};
  if (!e.title.trim()) out.title = 'Give the event a title.';
  if (Number.isNaN(Date.parse(e.start))) out.start = 'Choose a start date and time.';
  if (!Number.isFinite(e.durationMinutes) || e.durationMinutes < 15) out.durationMinutes = 'Events last at least 15 minutes.';
  if (e.participantLimit !== null && (!Number.isInteger(e.participantLimit) || e.participantLimit < 1)) out.participantLimit = 'Use a whole number, or leave empty for no limit.';
  return out;
}
