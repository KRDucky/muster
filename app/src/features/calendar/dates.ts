import type { CalendarEvent } from '@/types/models';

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
