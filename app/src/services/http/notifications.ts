import type { AppNotification, Id } from '@/types/models';
import type { NotificationService, Page } from '../types';
import type { ServerApi } from './serverAccess';
import { acrossServers, readAllPages } from './acrossServers';
import { tag, untag } from './scopedId';

type Rec = Record<string, unknown>;
const isRec = (v: unknown): v is Rec => typeof v === 'object' && v !== null && !Array.isArray(v);
const str = (v: unknown): v is string => typeof v === 'string';

/** Kinds the server sends today (API.md "Notifications"); anything else is left out. */
const KINDS = new Set(['mention', 'event', 'task']);
/** Target fields that are ids on the notification's server, and those that are not. */
const TARGET_IDS = ['channelId', 'messageId', 'eventId', 'taskId'] as const;

/** One mapper for REST and `notification.created`: every id tagged, or `null` if it doesn't check out. */
export function toNotification(origin: string, wire: unknown): AppNotification | null {
  if (!isRec(wire) || !str(wire.id) || !str(wire.kind) || !KINDS.has(wire.kind) || !str(wire.title) || !str(wire.body)
    || !str(wire.createdAt) || typeof wire.read !== 'boolean' || !(wire.snoozedUntil === null || str(wire.snoozedUntil)) || !isRec(wire.target)) return null;
  const target: AppNotification['target'] = {};
  for (const key of TARGET_IDS) {
    const value = wire.target[key];
    if (value === undefined || value === null) continue;
    if (!str(value)) return null;
    target[key] = tag(origin, value);
  }
  if (str(wire.target.occurrence)) target.occurrence = wire.target.occurrence;
  return {
    id: tag(origin, wire.id), kind: wire.kind as AppNotification['kind'], title: wire.title, body: wire.body,
    createdAt: wire.createdAt, read: wire.read, snoozedUntil: wire.snoozedUntil, target,
  };
}

const MAX_IDS = 100;

export function createNotifications(api: ServerApi, onLeftOut: (list: string, origins: string[]) => void): NotificationService {
  const on = async (origin: string): Promise<AppNotification[]> => {
    const items = await readAllPages<unknown>((cursor) => {
      const query = new URLSearchParams({ limit: '100' });
      if (cursor) query.set('cursor', cursor);
      return api.call<Page<unknown>>(origin, '/notifications', { query });
    });
    return items.map((w) => toNotification(origin, w)).filter((n): n is AppNotification => n !== null);
  };
  return {
    async list() {
      const down = api.unreachable();
      const all = await acrossServers(api.signedIn(), on, (failed) => onLeftOut('notifications', [...down, ...failed]));
      return all.sort((a, b) => b.createdAt.localeCompare(a.createdAt));
    },
    async markRead(ids: Id[], read: boolean) {
      const byServer = new Map<string, string[]>();
      for (const id of ids) {
        const { origin, id: wire } = untag(id);
        byServer.set(origin, [...(byServer.get(origin) ?? []), wire]);
      }
      for (const [origin, wires] of byServer) {
        for (let i = 0; i < wires.length; i += MAX_IDS) {
          // In order, so a server never sees two of our batches at once.
          // oxlint-disable-next-line no-await-in-loop
          await api.call(origin, '/notifications/read', { method: 'POST', body: { ids: wires.slice(i, i + MAX_IDS), read } });
        }
      }
    },
    async snooze(id: Id, until: string) {
      const { origin, id: wire } = untag(id);
      await api.call(origin, `/notifications/${wire}/snooze`, { method: 'PUT', body: { until } });
    },
  };
}
