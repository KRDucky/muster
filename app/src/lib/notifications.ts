import { useEffect, useState } from 'react';
import type { AppNotification } from '@/types/models';

type Snoozable = Pick<AppNotification, 'read' | 'snoozedUntil'>;

/** Snoozed until `snoozedUntil`; after that it is back (API.md "Notifications": clients hide them until then). */
export const isSnoozed = (n: Snoozable, now = new Date()) => n.snoozedUntil !== null && new Date(n.snoozedUntil) > now;

/**
 * Re-renders when the earliest snooze in `list` runs out, so a snoozed notification comes back on time
 * rather than at the next refetch.
 */
export function useSnoozeExpiry(list: Snoozable[] | undefined) {
  const [, setTick] = useState(0);
  const now = Date.now();
  const next = Math.min(...(list ?? []).flatMap((n) => { const at = n.snoozedUntil ? Date.parse(n.snoozedUntil) : NaN; return at > now ? [at] : []; }));
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    // A timer's delay is a 32-bit count of ms (about 24 days); a later snooze re-arms on the way.
    const timer = setTimeout(() => setTick((t) => t + 1), Math.min(Math.max(0, next - Date.now()) + 50, 2 ** 31 - 1));
    return () => clearTimeout(timer);
  }, [next]);
}

/** What the bell counts: unread and not snoozed right now. */
export const unreadCount = (list: Snoozable[], now = new Date()) => list.filter((n) => !n.read && !isSnoozed(n, now)).length;
