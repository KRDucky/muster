import type { Id } from '@/types/models';
import type { ConnectionState, RealtimeEvent, RealtimeService, ServerConnectionService } from '../types';
import { MAX_BACKOFF_MS, MIN_BACKOFF_MS, realtimeUrl, type OpenLink, type RealtimeLink } from './realtimeLink';
import { toNotification } from './notifications';
import { tag } from './scopedId';
import { toMessage } from './messages';
import { toThread } from './forums';

/**
 * Realtime events from every signed-in server (API.md "Realtime events").
 *
 * - A server gets a socket while it is `authenticated`, and loses it on any state
 *   but `reconnecting` (signed out, session ended, removed, unreachable).
 * - While its socket reconnects the server shows `reconnecting`; it returns to
 *   `authenticated` on the server's `ready`.
 * - Close `4001` (session ended or closed by the server) stops the socket and
 *   re-checks the session over REST: a dead session signs the server out, a live
 *   one reconnects. Repeated `4001`s back off, so a full queue cannot spin.
 * - Close `4029` (10 sockets already open for the account) stops the socket and
 *   tries again a minute later; REST keeps working meanwhile.
 * - Only events the app understands, in the shape it expects, are passed on (message
 *   created/updated/deleted, forum threads, presence, notifications, voice joined/updated/left).
 *   `connection.state` is the client's own: `online` once every socket is ready,
 *   which the app answers by refetching (the server keeps no replay log).
 */

export interface RealtimeSession {
  token(origin: Id): string | null;
  /** The socket dropped (`false`) or is ready again (`true`); moves the server between `authenticated` and `reconnecting`. */
  linkState(origin: Id, up: boolean): void;
  /** Re-reads the session over REST, which signs the server out if the session is gone. */
  recheck(origin: Id): Promise<unknown>;
}

export interface RealtimeOptions {
  /** Wait after `4029` before trying again. */
  busyRetryMs?: number;
}

interface Entry { link: RealtimeLink | null; online: boolean }

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null;

/** Turns a text frame into an app event, or `null` for anything else (unknown types, bad shapes, `ready`). */
export function parseRealtimeEvent(text: string): RealtimeEvent | null {
  let frame: unknown;
  try { frame = JSON.parse(text); } catch { return null; }
  if (!isObject(frame)) return null;
  switch (frame.type) {
    case 'message.created':
    case 'message.updated':
      return isObject(frame.message) && typeof frame.message.channelId === 'string' ? (frame as RealtimeEvent) : null;
    case 'message.deleted':
      return typeof frame.messageId === 'string' && typeof frame.channelId === 'string' ? (frame as RealtimeEvent) : null;
    case 'typing.started':
      return typeof frame.channelId === 'string' && typeof frame.userId === 'string' ? { type: 'typing.started', channelId: frame.channelId, userId: frame.userId } : null;
    case 'channel.read':
      return typeof frame.channelId === 'string' && typeof frame.lastReadId === 'string' ? { type: 'channel.read', channelId: frame.channelId, lastReadId: frame.lastReadId } : null;
    case 'voice.joined':
    case 'voice.updated':
    case 'voice.left':
      return typeof frame.channelId === 'string' && typeof frame.userId === 'string' ? (frame as RealtimeEvent) : null;
    case 'presence.changed':
      return typeof frame.userId === 'string' && typeof frame.presence === 'string' ? (frame as RealtimeEvent) : null;
    case 'notification.created':
      return isObject(frame.notification) ? (frame as RealtimeEvent) : null;
    case 'forum.thread.created':
    case 'forum.thread.updated':
      return isObject(frame.thread) ? (frame as RealtimeEvent) : null;
    case 'forum.thread.deleted':
      return typeof frame.threadId === 'string' && typeof frame.channelId === 'string' ? { type: 'forum.thread.deleted', threadId: frame.threadId, channelId: frame.channelId } : null;
    default:
      return null;
  }
}

/**
 * Tags an event's ids with the server whose socket delivered it (design 2026-12-11 §1).
 * Messages go through the same mapper as REST; one that does not check out is dropped (`null`).
 */
export function tagEvent(origin: string, event: RealtimeEvent): RealtimeEvent | null {
  switch (event.type) {
    case 'message.created':
    case 'message.updated':
      try {
        return { ...event, message: toMessage(origin, event.message) };
      } catch {
        return null;
      }
    case 'message.deleted':
      return { ...event, messageId: tag(origin, event.messageId), channelId: tag(origin, event.channelId) };
    case 'typing.started':
      return { ...event, channelId: tag(origin, event.channelId), userId: tag(origin, event.userId) };
    case 'channel.read':
      return { ...event, channelId: tag(origin, event.channelId), lastReadId: tag(origin, event.lastReadId) };
    case 'presence.changed':
      return { ...event, userId: tag(origin, event.userId) };
    case 'voice.room.updated':
      return { ...event, room: { ...event.room, id: tag(origin, event.room.id), channelId: tag(origin, event.room.channelId) } };
    case 'voice.joined':
    case 'voice.updated':
    case 'voice.left':
      return { ...event, communityId: tag(origin, event.communityId), channelId: tag(origin, event.channelId), userId: tag(origin, event.userId) };
    case 'notification.created': {
      const notification = toNotification(origin, event.notification);
      return notification ? { ...event, notification } : null;
    }
    case 'forum.thread.created':
    case 'forum.thread.updated':
      try {
        return { ...event, thread: toThread(origin, event.thread) };
      } catch {
        return null;
      }
    case 'forum.thread.deleted':
      return { ...event, threadId: tag(origin, event.threadId), channelId: tag(origin, event.channelId) };
    default:
      return event;
  }
}

export function createRealtime(
  servers: ServerConnectionService,
  session: RealtimeSession,
  openLink: OpenLink,
  options: RealtimeOptions = {},
): RealtimeService {
  const busyRetryMs = options.busyRetryMs ?? 60_000;
  const entries = new Map<Id, Entry>();
  const timers = new Map<Id, ReturnType<typeof setTimeout>>();
  const authFailures = new Map<Id, number>();
  const listeners = new Set<(e: RealtimeEvent) => void>();
  let current: ConnectionState = 'offline';

  const emit = (event: RealtimeEvent) => listeners.forEach((listener) => listener(event));

  const aggregate = (): ConnectionState => {
    if (entries.size === 0) return 'offline';
    return [...entries.values()].every((e) => e.online) ? 'online' : 'reconnecting';
  };
  const refresh = () => {
    const next = aggregate();
    if (next === current) return;
    current = next;
    emit({ type: 'connection.state', state: next });
  };

  const later = (origin: Id, ms: number, run: () => void) => {
    clearTimeout(timers.get(origin));
    timers.set(origin, setTimeout(() => { timers.delete(origin); run(); }, ms));
  };

  function stop(origin: Id) {
    const entry = entries.get(origin);
    if (!entry) return;
    entries.delete(origin);
    entry.link?.close();
    refresh();
  }

  function start(origin: Id) {
    if (entries.has(origin)) return;
    const token = session.token(origin);
    if (!token) return;
    const entry: Entry = { link: null, online: false };
    const live = () => entries.get(origin) === entry;
    entries.set(origin, entry);
    entry.link = openLink(realtimeUrl(origin), token, {
      state(state) {
        if (!live()) return;
        entry.online = state === 'authenticated';
        if (state === 'authenticated') {
          authFailures.delete(origin);
          session.linkState(origin, true);
        } else if (state === 'reconnecting') {
          session.linkState(origin, false);
        } else if (state === 'disconnected') {
          // The transport refused to open it at all: retrying would fail the same way.
          stop(origin);
          return;
        }
        refresh();
      },
      close(code) {
        if (!live()) return;
        if (code === 4001) {
          stop(origin);
          session.linkState(origin, false);
          const failures = authFailures.get(origin) ?? 0;
          authFailures.set(origin, failures + 1);
          later(origin, Math.min(MIN_BACKOFF_MS * 2 ** failures, MAX_BACKOFF_MS), () => { void session.recheck(origin); });
        } else if (code === 4029) {
          stop(origin);
          // Signing out meanwhile cancels this (see the subscription below).
          later(origin, busyRetryMs, () => start(origin));
        }
      },
      message(text) {
        if (!live()) return;
        const event = parseRealtimeEvent(text);
        const tagged = event && tagEvent(origin, event);
        if (tagged) emit(tagged);
      },
    });
    refresh();
  }

  servers.subscribe((origin, state) => {
    if (state === 'authenticated') start(origin);
    else if (state !== 'reconnecting') {
      clearTimeout(timers.get(origin));
      timers.delete(origin);
      stop(origin);
    }
  });
  // Servers already signed in before this service existed.
  void servers.list().then((list) => list.forEach((s) => { if (servers.state(s.id) === 'authenticated') start(s.id); }), () => undefined);

  return {
    subscribe(listener) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    state: () => current,
  };
}
