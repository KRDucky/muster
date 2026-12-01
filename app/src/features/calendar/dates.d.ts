import type { CalendarEvent } from '@/types/models';
/** Pure date helpers (unit-tested). */
export declare function monthGrid(cursor: Date): {
    date: Date;
    inMonth: boolean;
}[];
/** Events occurring on `day`, expanding weekly/monthly recurrence from the start date. */
export declare function expandOccurrences(events: CalendarEvent[], day: Date): CalendarEvent[];
