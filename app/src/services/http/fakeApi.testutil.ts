import { vi } from 'vitest';
import type { ServerApi } from './serverAccess';
import type { RequestOptions } from './client';

/** A route answers with a value, or a function of the request's query; an `Error` answer is thrown, like a refusal. */
export type Routes = Record<string, unknown | ((query: URLSearchParams) => unknown)>;

/** A signed-in API over fixed routes per server; `null` routes table = the server is down. */
export function fakeApi(servers: Record<string, Routes | null>, unreachable: string[] = []) {
  const calls: { origin: string; path: string; method: string; body?: unknown; settings: RequestOptions }[] = [];
  const call = vi.fn(async (origin: string, path: string, settings: RequestOptions = {}) => {
    const method = settings.method ?? 'GET';
    calls.push({ origin, path, method, body: settings.body, settings });
    const routes = servers[origin];
    if (!routes) throw new TypeError('Failed to fetch');
    const key = `${method} ${path}`;
    if (!(key in routes)) throw Object.assign(new Error(`no route ${origin} ${key}`), { code: 'not_found' });
    const value = routes[key];
    const out = typeof value === 'function' ? value(settings.query ?? new URLSearchParams()) : value;
    if (out instanceof Error) throw out;
    return out;
  });
  const api: ServerApi = { call: call as ServerApi['call'], signedIn: () => Object.keys(servers), unreachable: () => unreachable };
  return { api, calls };
}

export const page = <T,>(items: T[]) => ({ items, nextCursor: null });
export const me = (id: string) => ({ id, username: id, displayName: id.toUpperCase(), isInstanceAdmin: false, bot: false });

/** A message as the server sends it (API.md "Messages"). */
export const wireMessage = (id: string, extra: object = {}) => ({
  id, channelId: 'c1', authorId: 'u1', webhook: null, automation: null, body: 'Hello **unit**', markup: 'markdown',
  createdAt: '2026-12-11T10:00:00Z', editedAt: null, replyToId: null, threadId: null, threadReplyCount: 0, pinned: false,
  reactions: [{ emoji: '🔥', count: 2, byMe: true }], attachments: [], embeds: [], ...extra,
});
