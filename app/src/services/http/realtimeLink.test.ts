import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { browserLink, MAX_BACKOFF_MS, MIN_BACKOFF_MS, realtimeUrl, tauriLink, type LinkEvents } from './realtimeLink';

class FakeSocket {
  sent: string[] = [];
  closedWith: number | undefined;
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: unknown }) => void) | null = null;
  onclose: ((e: { code: number; reason: string }) => void) | null = null;
  constructor(public url: string) {}
  send(text: string) { this.sent.push(text); }
  close(code: number) { this.closedWith = code; }
  // Test helpers: what the server or network does.
  open() { this.onopen?.(); }
  receive(data: unknown) { this.onmessage?.({ data }); }
  drop(code = 1006, reason = '') { this.onclose?.({ code, reason }); }
}

function recorder() {
  const log: string[] = [];
  const events: LinkEvents = {
    state: (s) => log.push(`state:${s}`),
    close: (code) => log.push(`close:${code}`),
    message: (text) => log.push(`message:${text}`),
  };
  return { log, events };
}

describe('realtimeUrl', () => {
  it('maps the server origin to its realtime socket', () => {
    expect(realtimeUrl('https://muster.example')).toBe('wss://muster.example/api/v1/realtime');
    expect(realtimeUrl('http://localhost:8080')).toBe('ws://localhost:8080/api/v1/realtime');
  });
});

describe('browserLink', () => {
  let sockets: FakeSocket[];
  const open = browserLink((url) => {
    const s = new FakeSocket(url);
    sockets.push(s);
    return s as unknown as WebSocket;
  });
  beforeEach(() => { sockets = []; vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it('sends the token only in the first frame, never in the URL, and reports ready', () => {
    const { log, events } = recorder();
    open('wss://a.example/api/v1/realtime', 'tok', events);
    const [socket] = sockets;
    expect(socket!.url).not.toContain('tok');
    socket!.open();
    expect(socket!.sent).toEqual([JSON.stringify({ type: 'auth', token: 'tok' })]);
    socket!.receive('{"type":"ready","userId":"u","presence":"online"}');
    socket!.receive('{"type":"presence.changed"}');
    socket!.receive(new ArrayBuffer(2));
    expect(log).toEqual([
      'state:connecting', 'state:authenticated',
      'message:{"type":"ready","userId":"u","presence":"online"}', 'message:{"type":"presence.changed"}',
    ]);
  });

  it('reconnects with doubling backoff, capped, and resets it after ready', () => {
    const { log, events } = recorder();
    open('wss://a.example/x', 'tok', events);
    let delay = MIN_BACKOFF_MS;
    for (let i = 0; i < 10; i++) {
      sockets.at(-1)!.drop();
      vi.advanceTimersByTime(delay - 1);
      const before = sockets.length;
      vi.advanceTimersByTime(1);
      expect(sockets.length).toBe(before + 1);
      delay = Math.min(delay * 2, MAX_BACKOFF_MS);
    }
    expect(delay).toBe(MAX_BACKOFF_MS);
    const latest = sockets.at(-1)!;
    latest.open();
    latest.receive('{"type":"ready"}');
    latest.drop(4009);
    vi.advanceTimersByTime(MIN_BACKOFF_MS);
    expect(sockets.at(-1)).not.toBe(latest);
    expect(log).toContain('close:4009');
  });

  it('stops for good when closed, including from inside the close handler', () => {
    let link: ReturnType<typeof open> | null = null;
    const { log, events } = recorder();
    link = open('wss://a.example/x', 'tok', { ...events, close: (code) => { log.push(`close:${code}`); link?.close(); } });
    sockets[0]!.drop(4001);
    vi.advanceTimersByTime(MAX_BACKOFF_MS * 2);
    expect(sockets).toHaveLength(1);
    expect(log).toEqual(['state:connecting', 'close:4001', 'state:disconnected']);
  });

  it('close() closes the socket and cancels a pending reconnect', () => {
    const { events } = recorder();
    const link = open('wss://a.example/x', 'tok', events);
    sockets[0]!.drop();
    link.close();
    vi.advanceTimersByTime(MAX_BACKOFF_MS);
    expect(sockets).toHaveLength(1);
    const second = open('wss://a.example/x', 'tok', events);
    second.close();
    expect(sockets[1]!.closedWith).toBe(1000);
  });
});

describe('tauriLink', () => {
  it('routes the Rust loop events by socket id and closes through ws_close', async () => {
    const handlers = new Map<string, (e: { payload: unknown }) => void>();
    const calls: [string, unknown][] = [];
    const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => { calls.push([command, args]); });
    const listen = async <T,>(name: string, handler: (e: { payload: T }) => void) => {
      handlers.set(name, handler as (e: { payload: unknown }) => void);
      return () => undefined;
    };
    const open = tauriLink(invoke, listen);
    const { log, events } = recorder();
    const link = open('wss://a.example/api/v1/realtime', 'tok', events);
    await vi.waitFor(() => expect(calls).toHaveLength(1));
    const [command, args] = calls[0]!;
    expect(command).toBe('ws_open');
    const { id, url, token } = (args as { request: { id: string; url: string; token: string } }).request;
    expect({ url, token }).toEqual({ url: 'wss://a.example/api/v1/realtime', token: 'tok' });

    handlers.get('transport-ws-state')!({ payload: { id: 'someone-else', state: 'authenticated' } });
    handlers.get('transport-ws-state')!({ payload: { id, state: 'authenticated' } });
    handlers.get('transport-ws-message')!({ payload: { id, text: '{"type":"ready"}' } });
    handlers.get('transport-ws-message')!({ payload: { id, binaryBase64: 'AA==' } });
    handlers.get('transport-ws-close')!({ payload: { id, code: 4009, reason: '' } });
    expect(log).toEqual(['state:authenticated', 'message:{"type":"ready"}', 'close:4009']);

    link.close();
    await vi.waitFor(() => expect(calls.at(-1)).toEqual(['ws_close', { id }]));
  });

  it('reports a refused open as a failed connection', async () => {
    const open = tauriLink(async () => { throw new Error('invalid url'); }, async () => () => undefined);
    const { log, events } = recorder();
    open('ftp://nope', 'tok', events);
    await vi.waitFor(() => expect(log).toEqual(['close:1006', 'state:disconnected']));
  });
});
