import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ServerConnectionState } from '@/types/capabilities';
import type { RealtimeEvent, ServerConnectionService } from '../types';
import { createRealtime, parseRealtimeEvent, type RealtimeSession } from './realtime';
import { MIN_BACKOFF_MS, type LinkEvents } from './realtimeLink';
import { wireMessage } from './fakeApi.testutil';
import { tag } from './scopedId';

const A = 'https://a.example';
const B = 'https://b.example';

/** Server states and the session hooks, as serverAccess provides them. */
function harness(initial: Record<string, ServerConnectionState> = {}) {
  const states = new Map(Object.entries(initial));
  const subs = new Set<(id: string, s: ServerConnectionState) => void>();
  const setState = (id: string, s: ServerConnectionState) => { states.set(id, s); subs.forEach((cb) => cb(id, s)); };
  const servers = {
    state: (id: string) => states.get(id) ?? 'disconnected',
    subscribe: (cb: (id: string, s: ServerConnectionState) => void) => { subs.add(cb); return () => subs.delete(cb); },
    list: async () => [...states.keys()].map((id) => ({ id })),
  } as unknown as ServerConnectionService;
  const tokens = new Map<string, string>([[A, 'token-a'], [B, 'token-b']]);
  const recheck = vi.fn(async (_origin: string) => undefined);
  const session: RealtimeSession = {
    token: (origin) => tokens.get(origin) ?? null,
    linkState(origin, up) {
      const s = states.get(origin);
      if (up && s === 'reconnecting') setState(origin, 'authenticated');
      else if (!up && s === 'authenticated') setState(origin, 'reconnecting');
    },
    recheck,
  };
  const links: { url: string; token: string; events: LinkEvents; closed: boolean }[] = [];
  const openLink = (url: string, token: string, events: LinkEvents) => {
    const link = { url, token, events, closed: false };
    links.push(link);
    return { close() { link.closed = true; } };
  };
  const realtime = createRealtime(servers, session, openLink, { busyRetryMs: 60_000 });
  const events: RealtimeEvent[] = [];
  realtime.subscribe((e) => events.push(e));
  const open = () => links.filter((l) => !l.closed);
  return { states, setState, tokens, recheck, links, open, realtime, events };
}

describe('realtime sockets per server', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it('opens one socket per signed-in server with that server’s own token', () => {
    const h = harness();
    h.setState(A, 'connecting');
    expect(h.links).toHaveLength(0);
    h.setState(A, 'authenticated');
    h.setState(B, 'authenticated');
    h.setState(A, 'authenticated');
    expect(h.links.map((l) => [l.url, l.token])).toEqual([
      ['wss://a.example/api/v1/realtime', 'token-a'],
      ['wss://b.example/api/v1/realtime', 'token-b'],
    ]);
  });

  it('picks up servers that were signed in before it started', async () => {
    const h = harness({ [A]: 'authenticated', [B]: 'signed-out' });
    await vi.waitFor(() => expect(h.links).toHaveLength(1));
    expect(h.links[0]!.token).toBe('token-a');
  });

  it('closes the socket when the server signs out, but not while it reconnects', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    h.setState(A, 'reconnecting');
    expect(h.open()).toHaveLength(1);
    h.setState(A, 'signed-out');
    expect(h.open()).toHaveLength(0);
  });

  it('shows the server reconnecting while its socket is down, and online only when every socket is ready', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    h.setState(B, 'authenticated');
    const [a, b] = h.links;
    expect(h.realtime.state()).toBe('reconnecting');
    a!.events.state('authenticated');
    expect(h.realtime.state()).toBe('reconnecting');
    b!.events.state('authenticated');
    expect(h.realtime.state()).toBe('online');
    a!.events.state('reconnecting');
    expect(h.states.get(A)).toBe('reconnecting');
    expect(h.realtime.state()).toBe('reconnecting');
    a!.events.state('authenticated');
    expect(h.states.get(A)).toBe('authenticated');
    expect(h.events.filter((e) => e.type === 'connection.state').map((e) => e.type === 'connection.state' && e.state))
      .toEqual(['reconnecting', 'online', 'reconnecting', 'online']);
    h.setState(A, 'signed-out');
    h.setState(B, 'signed-out');
    expect(h.realtime.state()).toBe('offline');
  });

  it('on 4001 stops the socket and re-checks the session, backing off on repeats', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    h.links[0]!.events.close(4001, '');
    expect(h.links[0]!.closed).toBe(true);
    expect(h.states.get(A)).toBe('reconnecting');
    vi.advanceTimersByTime(MIN_BACKOFF_MS);
    expect(h.recheck).toHaveBeenCalledTimes(1);

    // The session is still good: REST re-check signs back in, a new socket opens, and is refused again.
    h.setState(A, 'connecting');
    h.setState(A, 'authenticated');
    expect(h.links).toHaveLength(2);
    h.links[1]!.events.close(4001, '');
    vi.advanceTimersByTime(MIN_BACKOFF_MS * 2 - 1);
    expect(h.recheck).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(1);
    expect(h.recheck).toHaveBeenCalledTimes(2);
  });

  it('on 4029 stops the socket and tries again a minute later, if still signed in', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    h.links[0]!.events.close(4029, '');
    expect(h.open()).toHaveLength(0);
    expect(h.states.get(A)).toBe('authenticated');
    vi.advanceTimersByTime(59_999);
    expect(h.links).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(h.links).toHaveLength(2);

    h.links[1]!.events.close(4029, '');
    h.setState(A, 'signed-out');
    vi.advanceTimersByTime(60_000);
    expect(h.links).toHaveLength(2);
  });

  it('leaves other close codes to the link, which reconnects by itself', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    for (const code of [1006, 4008, 4009]) h.links[0]!.events.close(code, '');
    expect(h.open()).toHaveLength(1);
    expect(h.recheck).not.toHaveBeenCalled();
  });

  it('passes on events from the live socket only', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    const first = h.links[0]!;
    first.events.message('{"type":"presence.changed","userId":"u1","presence":"idle"}');
    h.setState(A, 'signed-out');
    first.events.message('{"type":"presence.changed","userId":"u2","presence":"idle"}');
    first.events.state('authenticated');
    expect(h.events.filter((e) => e.type === 'presence.changed')).toEqual([{ type: 'presence.changed', userId: tag(A, 'u1'), presence: 'idle' }]);
    expect(h.realtime.state()).toBe('offline');
  });

  it('tags every id in an event with the server whose socket it came from', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    h.setState(B, 'authenticated');
    const [onA, onB] = h.links;
    onB!.events.message(JSON.stringify({ type: 'message.created', message: wireMessage('m1', { body: 'hi' }) }));
    onA!.events.message(JSON.stringify({ type: 'message.deleted', messageId: 'm2', channelId: 'c2' }));
    onA!.events.message(JSON.stringify({ type: 'voice.left', communityId: 'k1', channelId: 'c3', userId: 'u3' }));
    const [created, deleted, left] = h.events.filter((e) => e.type !== 'connection.state');
    expect(created).toMatchObject({ message: { id: tag(B, 'm1'), channelId: tag(B, 'c1'), authorId: tag(B, 'u1'), replyToId: null, body: 'hi' } });
    expect(deleted).toEqual({ type: 'message.deleted', messageId: tag(A, 'm2'), channelId: tag(A, 'c2') });
    expect(left).toEqual({ type: 'voice.left', communityId: tag(A, 'k1'), channelId: tag(A, 'c3'), userId: tag(A, 'u3') });
    // A webhook's post has no author account: it stays null rather than becoming a tagged "null".
    onA!.events.message(JSON.stringify({ type: 'message.created', message: wireMessage('m3', { authorId: null, webhook: { id: null, name: 'CI bot' } }) }));
    expect(h.events.at(-1)).toMatchObject({ message: { authorId: null, authorName: 'CI bot' } });
  });

  it('passes forum thread events on, tagged', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    const [onA] = h.links;
    const thread = { id: 't1', channelId: 'c1', title: 'T', tags: [], authorId: 'u1', replyCount: 0, createdAt: '2026-12-11T10:00:00Z', lastActivityAt: '2026-12-11T10:00:00Z', pinned: false, locked: false };
    onA!.events.message(JSON.stringify({ type: 'forum.thread.created', thread }));
    onA!.events.message(JSON.stringify({ type: 'forum.thread.deleted', threadId: 't1', channelId: 'c1' }));
    const [created, deleted] = h.events.filter((e) => e.type !== 'connection.state');
    expect(created).toMatchObject({ type: 'forum.thread.created', thread: { id: tag(A, 't1'), channelId: tag(A, 'c1') } });
    expect(deleted).toEqual({ type: 'forum.thread.deleted', threadId: tag(A, 't1'), channelId: tag(A, 'c1') });
  });

  it('drops a message event with a bad message', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    const before = h.events.length;
    h.links[0]!.events.message(JSON.stringify({ type: 'message.updated', message: { channelId: 'c1' } }));
    expect(h.events.slice(before).filter((e) => e.type !== 'connection.state')).toEqual([]);
  });

  it('parses and tags typing and read events', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    const link = h.links[0]!;
    link.events.message(JSON.stringify({ type: 'typing.started', channelId: 'c1', userId: 'u2' }));
    link.events.message(JSON.stringify({ type: 'channel.read', channelId: 'c1', lastReadId: 'm5' }));
    link.events.message(JSON.stringify({ type: 'typing.started', channelId: 'c1' }));
    link.events.message(JSON.stringify({ type: 'channel.read', channelId: 'c1' }));
    expect(h.events.filter((e) => e.type === 'typing.started' || e.type === 'channel.read')).toEqual([
      { type: 'typing.started', channelId: tag(A, 'c1'), userId: tag(A, 'u2') },
      { type: 'channel.read', channelId: tag(A, 'c1'), lastReadId: tag(A, 'm5') },
    ]);
  });

  it('stops a socket the transport refused to open', () => {
    const h = harness();
    h.setState(A, 'authenticated');
    h.links[0]!.events.state('disconnected');
    expect(h.links[0]!.closed).toBe(true);
    expect(h.realtime.state()).toBe('offline');
  });
});

describe('parseRealtimeEvent', () => {
  it('passes events the app understands, in the expected shape', () => {
    expect(parseRealtimeEvent('{"type":"message.created","message":{"id":"m","channelId":"c"}}')).toMatchObject({ type: 'message.created' });
    expect(parseRealtimeEvent('{"type":"notification.created","notification":{"id":"n"}}')).toMatchObject({ type: 'notification.created' });
    expect(parseRealtimeEvent('{"type":"message.deleted","messageId":"m","channelId":"c"}')).toMatchObject({ type: 'message.deleted', channelId: 'c' });
    for (const type of ['voice.joined', 'voice.updated', 'voice.left']) {
      expect(parseRealtimeEvent(`{"type":"${type}","communityId":"k","channelId":"c","userId":"u","muted":false,"deafened":false}`))
        .toMatchObject({ type, channelId: 'c' });
    }
  });

  it('drops ready, client-only, unknown and malformed frames', () => {
    for (const text of [
      '{"type":"ready","userId":"u"}',
      '{"type":"connection.state","state":"online"}',
      '{"type":"typing.started","channelId":"c"}',
      '{"type":"message.created"}',
      '{"type":"message.created","message":{"channelId":7}}',
      '{"type":"presence.changed","userId":"u"}',
      '{"type":"message.deleted","messageId":"m"}',
      '{"type":"voice.left","userId":"u"}',
      'not json',
      'null',
    ]) expect(parseRealtimeEvent(text)).toBeNull();
  });
});
