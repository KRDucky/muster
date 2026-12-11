import { vi } from 'vitest';
import type { ServerApi } from './serverAccess';
import type { RequestOptions } from './client';

export type Routes = Record<string, unknown | (() => unknown)>;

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
    return typeof value === 'function' ? value() : value;
  });
  const api: ServerApi = { call: call as ServerApi['call'], signedIn: () => Object.keys(servers), unreachable: () => unreachable };
  return { api, calls };
}

export const page = <T,>(items: T[]) => ({ items, nextCursor: null });
export const me = (id: string) => ({ id, username: id, displayName: id.toUpperCase(), isInstanceAdmin: false, bot: false });
