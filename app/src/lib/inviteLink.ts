import { normalizeServerOrigin } from '@/services/http/client';

/**
 * Invite links are the client's own format, `<server>/invite/<code>`: the server hands out
 * only the code (API.md "Invites"), and the link carries which server it belongs to.
 */
const CODE = /^[A-Za-z0-9_-]{4,64}$/;

export function parseInvite(input: string): { origin: string; code: string } | { code: string } | null {
  const value = input.trim();
  if (CODE.test(value)) return { code: value };
  const match = /^(.+?)\/invite\/([^/?#]*)$/.exec(value);
  if (!match) return null;
  const [, server = '', code = ''] = match;
  if (!CODE.test(code)) return null;
  try {
    return { origin: normalizeServerOrigin(server), code };
  } catch {
    return null;
  }
}

export const inviteLink = (origin: string, code: string) => `${origin}/invite/${code}`;

/** An invite opened as a page of the server that served this app: `/invite/<code>`. */
export function inviteFromLocation(pathname: string, origin: string): { origin: string; code: string } | null {
  const match = /^\/invite\/([^/]+)\/?$/.exec(pathname);
  const code = match?.[1] ?? '';
  return CODE.test(code) ? { origin, code } : null;
}
