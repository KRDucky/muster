import type { AppNotification } from '@/types/models';

type Snoozable = Pick<AppNotification, 'read' | 'snoozedUntil'>;

/** Snoozed until `snoozedUntil`; after that it is back (API.md "Notifications": clients hide them until then). */
export const isSnoozed = (n: Snoozable, now = new Date()) => n.snoozedUntil !== null && new Date(n.snoozedUntil) > now;

/** What the bell counts: unread and not snoozed right now. */
export const unreadCount = (list: Snoozable[], now = new Date()) => list.filter((n) => !n.read && !isSnoozed(n, now)).length;
