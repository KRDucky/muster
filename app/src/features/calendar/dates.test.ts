import { describe, expect, it } from 'vitest';
import { dayKey, dayOffsets, fromZonedInput, monthGrid, occurrencesOn, rangeFor, toZonedInput, validateEventInput } from './dates';

describe('calendar dates', () => {
  it('builds a Monday-first month grid in whole weeks', () => {
    const g = monthGrid(new Date(2026, 11, 1));
    expect(g.length % 7).toBe(0);
    expect(g[0]!.date.getDay()).toBe(1);
  });

  it("places an occurrence on its day in the display time zone", () => {
    expect(dayKey('2026-11-07T00:30:00Z', 'UTC')).toBe('2026-11-07');
    expect(dayKey('2026-11-07T00:30:00Z', 'America/Chicago')).toBe('2026-11-06');
    const e = { occurrenceStart: '2026-11-07T00:30:00Z' };
    expect(occurrencesOn([e], new Date(2026, 10, 6), 'America/Chicago')).toHaveLength(1);
    expect(occurrencesOn([e], new Date(2026, 10, 7), 'America/Chicago')).toHaveLength(0);
  });

  it('positions an occurrence in a day column by its local start in the display zone', () => {
    expect(dayOffsets({ occurrenceStart: '2026-11-07T06:00:00Z', durationMinutes: 120 }, 'UTC')).toEqual({ top: 6 / 24, height: 2 / 24 });
    expect(dayOffsets({ occurrenceStart: '2026-11-07T23:00:00Z', durationMinutes: 180 }, 'UTC')).toEqual({ top: 23 / 24, height: 1 / 24 });
  });

  it('converts a wall-clock time in a zone to the instant and back, across daylight saving', () => {
    expect(fromZonedInput('2026-10-23T19:00', 'America/Chicago')).toBe('2026-10-24T00:00:00.000Z');
    expect(fromZonedInput('2026-11-06T19:00', 'America/Chicago')).toBe('2026-11-07T01:00:00.000Z');
    expect(fromZonedInput('2026-11-06T19:00', 'UTC')).toBe('2026-11-06T19:00:00.000Z');
    expect(toZonedInput('2026-11-07T01:00:00Z', 'America/Chicago')).toBe('2026-11-06T19:00');
  });

  it('asks for the shown range with a day to spare on each side', () => {
    const r = rangeFor('day', new Date(2026, 11, 10));
    expect(new Date(r.from).getTime()).toBe(new Date(2026, 11, 9).getTime());
    expect(new Date(r.to).getTime()).toBe(new Date(2026, 11, 12).getTime());
    const m = rangeFor('month', new Date(2026, 11, 10));
    expect((Date.parse(m.to) - Date.parse(m.from)) / 864e5).toBeLessThanOrEqual(100);
  });

  it("checks the server's limits before sending", () => {
    expect(validateEventInput({ title: ' ', start: 'x', durationMinutes: 0, participantLimit: 0 })).toEqual({
      title: expect.any(String), start: expect.any(String), durationMinutes: expect.any(String), participantLimit: expect.any(String),
    });
    expect(validateEventInput({ title: 'Op', start: '2026-11-07T01:00:00Z', durationMinutes: 10081, participantLimit: null }).durationMinutes).toBeTruthy();
    expect(validateEventInput({ title: 'Op', start: '2026-11-07T01:00:00Z', durationMinutes: 5, participantLimit: 10 })).toEqual({});
  });
});
