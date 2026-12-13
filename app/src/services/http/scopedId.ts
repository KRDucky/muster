import type { Id } from '@/types/models';
import { ApiError, normalizeServerOrigin } from './client';

/**
 * Server-tagged ids (design 2026-12-11 §1): every id that comes from a server is
 * `<origin>|<serverId>`, so a call always knows which server owns what it names.
 * Mock data keeps plain ids; the HTTP layer never accepts them.
 */

const badId = () => new ApiError('invalid_id', 'This item does not belong to a known server.');

function split(id: string): { origin: string; id: string } | undefined {
  const at = id.lastIndexOf('|');
  if (at <= 0 || at === id.length - 1) return undefined;
  const origin = id.slice(0, at);
  try {
    if (normalizeServerOrigin(origin) !== origin) return undefined;
  } catch {
    return undefined;
  }
  return { origin, id: id.slice(at + 1) };
}

export const tag = (origin: string, id: string): Id => `${origin}|${id}`;

/** `https://a.example:8781` → `a.example:8781`, as people see a server named. */
export const hostOf = (origin: string): string => new URL(origin).host;

export const tagOrNull = (origin: string, id: string | null): Id | null => (id === null ? null : tag(origin, id));

/** A server id goes into a request path as it is: one that could change the path is never sent. */
const unsafePart = (part: string) => /[/#?\\]/.test(part) || part === '.' || part === '..';

export function untag(id: Id): { origin: string; id: string } {
  const parts = split(id);
  if (!parts || unsafePart(parts.id)) throw badId();
  return parts;
}

export const originOf = (id: Id | null | undefined): string | undefined => (id ? split(id)?.origin : undefined);

/** The one server every id names; ids from different servers never go into one call. */
export function sameServer(...ids: Id[]): string {
  const [first, ...rest] = ids.map((id) => untag(id).origin);
  if (first === undefined || rest.some((origin) => origin !== first)) throw badId();
  return first;
}
