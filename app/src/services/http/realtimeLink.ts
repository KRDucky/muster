/**
 * One realtime socket to one server (API.md "Realtime events"). A link sends the
 * auth frame first, reports `authenticated` once the server's `ready` frame arrives,
 * and reconnects with backoff after any drop until `close()` is called. What a close
 * code means is decided by the caller (`realtime.ts`), which closes the link to stop it.
 *
 * Two implementations with the same behaviour: the browser's WebSocket, and the
 * desktop's Rust socket loop (`ws_open` / `ws_close`, `src-tauri/src/transport_cmd.rs`),
 * because the desktop webview never talks to a server itself.
 */

export type LinkState = 'connecting' | 'authenticated' | 'reconnecting' | 'disconnected';

export interface LinkEvents {
  state(state: LinkState): void;
  /** Every close the server or network causes, before any reconnect. */
  close(code: number, reason: string): void;
  /** Every text frame, `ready` included. */
  message(text: string): void;
}

export interface RealtimeLink { close(): void }
export type OpenLink = (url: string, token: string, events: LinkEvents) => RealtimeLink;

/** The same bounds as the Rust loop; the browser link also resets after a successful `ready`. */
export const MIN_BACKOFF_MS = 250;
export const MAX_BACKOFF_MS = 30_000;

export const authFrame = (token: string) => JSON.stringify({ type: 'auth', token });

export function isReadyFrame(text: string): boolean {
  try {
    const frame: unknown = JSON.parse(text);
    return typeof frame === 'object' && frame !== null && (frame as { type?: unknown }).type === 'ready';
  } catch {
    return false;
  }
}

/** `https://host` → `wss://host/api/v1/realtime`. Origins are already normalized. */
export function realtimeUrl(origin: string): string {
  const url = new URL('/api/v1/realtime', origin);
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
  return url.toString();
}

type SocketFactory = (url: string) => WebSocket;

export function browserLink(createSocket: SocketFactory = (url) => new WebSocket(url)): OpenLink {
  return (url, token, events) => {
    let socket: WebSocket | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let backoff = MIN_BACKOFF_MS;
    let closed = false;

    const open = () => {
      events.state('connecting');
      let authenticated = false;
      const ws = createSocket(url);
      socket = ws;
      ws.onopen = () => ws.send(authFrame(token));
      ws.onmessage = (event: MessageEvent) => {
        if (typeof event.data !== 'string') return;
        if (!authenticated && isReadyFrame(event.data)) {
          authenticated = true;
          backoff = MIN_BACKOFF_MS;
          events.state('authenticated');
        }
        events.message(event.data);
      };
      ws.onclose = (event: CloseEvent) => {
        if (socket !== ws || closed) return;
        socket = null;
        events.close(event.code, event.reason);
        if (closed) return; // the close handler may have stopped the link
        events.state('reconnecting');
        timer = setTimeout(open, backoff);
        backoff = Math.min(backoff * 2, MAX_BACKOFF_MS);
      };
    };
    open();

    return {
      close() {
        if (closed) return;
        closed = true;
        clearTimeout(timer);
        const ws = socket;
        socket = null;
        ws?.close(1000);
        events.state('disconnected');
      },
    };
  };
}

type Invoke = (command: string, args?: Record<string, unknown>) => Promise<unknown>;
type Listen = <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>;

/** Desktop: the Rust loop owns the socket, the auth frame and reconnects; this routes its events by id. */
export function tauriLink(invoke: Invoke, listen: Listen): OpenLink {
  const links = new Map<string, LinkEvents>();
  const listening = Promise.all([
    listen<{ id: string; state: LinkState }>('transport-ws-state', ({ payload }) => links.get(payload.id)?.state(payload.state)),
    listen<{ id: string; code: number; reason: string }>('transport-ws-close', ({ payload }) => links.get(payload.id)?.close(payload.code, payload.reason)),
    listen<{ id: string; text?: string }>('transport-ws-message', ({ payload }) => {
      if (typeof payload.text === 'string') links.get(payload.id)?.message(payload.text);
    }),
  ]);

  return (url, token, events) => {
    const id = crypto.randomUUID();
    let closed = false;
    links.set(id, events);
    const opened = listening.then(() => invoke('ws_open', { request: { id, url, token } }));
    opened.catch(() => {
      // Refused before any socket existed (bad URL, unusable token): report it like a failed connect.
      if (closed) return;
      events.close(1006, '');
      events.state('disconnected');
      links.delete(id);
    });
    return {
      close() {
        if (closed) return;
        closed = true;
        void opened.then(() => invoke('ws_close', { id })).catch(() => undefined)
          .finally(() => links.delete(id));
      },
    };
  };
}
