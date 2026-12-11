import { describe, expect, it } from 'vitest';
import { isSnoozed, unreadCount } from './notifications';

const n = (read: boolean, snoozedUntil: string | null) => ({ read, snoozedUntil });
const now = new Date('2026-12-11T12:00:00Z');

describe('snoozed notifications', () => {
  it('is snoozed only until its time', () => {
    expect(isSnoozed(n(false, '2026-12-11T13:00:00Z'), now)).toBe(true);
    expect(isSnoozed(n(false, '2026-12-11T11:00:00Z'), now)).toBe(false);
    expect(isSnoozed(n(false, null), now)).toBe(false);
  });

  it('counts unread ones that are not snoozed right now', () => {
    expect(unreadCount([n(false, null), n(false, '2026-12-11T13:00:00Z'), n(false, '2026-12-11T11:00:00Z'), n(true, null)], now)).toBe(2);
  });
});
