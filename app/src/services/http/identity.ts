import type { Id, User } from '@/types/models';
import type { IdentityService, RealtimeService, ServerConnectionService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { notAvailable } from './notAvailable';
import { hostOf, originOf, tag, untag } from './scopedId';

/** The user fields every source carries: `/auth/me`, members lists, DM participants. */
export interface WireUser { id: string; username: string; displayName: string }

export interface UserDirectory {
  /**
   * Records or refreshes someone; an empty username or no presence keeps what was known. A presence read in a
   * snapshot started at `since` (see `version`) never overwrites a realtime change that arrived after that,
   * and a read started before that server's session ended records nobody.
   */
  put(origin: string, wire: WireUser, presence?: User['presence'], since?: number): User;
  get(id: Id): User | undefined;
  /** Counts presence events and ended sessions: take it before reading a snapshot. */
  version(): number;
}

/** Someone this client has not seen: shown, never looked up (there is no lookup route). */
function unknown(id: Id): User {
  const origin = originOf(id);
  return { id, handle: '', instanceHost: origin ? hostOf(origin) : '', displayName: 'Unknown member', presence: 'offline', activity: null };
}

/**
 * Who people are, per server (design 2026-12-11 §3–4). The API has no lookup of users by id,
 * so names come from what the client has already seen; anyone else is "Unknown member".
 */
export function createIdentity(api: ServerApi, realtime?: RealtimeService, servers?: ServerConnectionService): IdentityService & { directory: UserDirectory } {
  const users = new Map<Id, User>();
  /** The latest presence event per user, numbered in arrival order. */
  const events = new Map<Id, { presence: User['presence']; at: number }>();
  let version = 0;
  /** When each server's session last ended, on the `version` count: reads started before it are stale. */
  const ended = new Map<string, number>();
  const stale = (origin: string, since: number | undefined) => since !== undefined && since < (ended.get(origin) ?? 0);
  const directory: UserDirectory = {
    put(origin, wire, given, since) {
      const id = tag(origin, wire.id);
      const known = users.get(id);
      const event = events.get(id);
      const presence = given && since !== undefined && event && event.at > since ? event.presence : given;
      const user: User = {
        id, handle: wire.username || known?.handle || '', instanceHost: hostOf(origin), displayName: wire.displayName,
        // Without a presence here: what I knew, else an event that came before I first recorded them.
        presence: presence ?? known?.presence ?? event?.presence ?? 'offline', activity: known?.activity ?? null,
      };
      if (!stale(origin, since)) users.set(user.id, user);
      return user;
    },
    get: (id) => users.get(id),
    version: () => version,
  };
  realtime?.subscribe((e) => {
    if (e.type !== 'presence.changed') return;
    events.set(e.userId, { presence: e.presence, at: ++version });
    const known = users.get(e.userId);
    if (known) users.set(known.id, { ...known, presence: e.presence });
  });
  // The account is gone (same trigger as the query cache purge): so is everyone that account saw there.
  servers?.subscribe((origin, state) => {
    if (state !== 'signed-out' && state !== 'pending-approval') return;
    ended.set(origin, ++version);
    for (const map of [users, events]) for (const id of [...map.keys()]) if (id.startsWith(`${origin}|`)) map.delete(id);
  });

  return {
    ...notAvailable({ setPresence: async (_p: User['presence']) => {} }),
    directory,
    async me(serverId) {
      const origin = serverId ?? api.signedIn()[0];
      // Never ask a server without a session: the 401 would end its session again and notify again.
      if (!origin || !api.signedIn().includes(origin)) throw new ApiError('unauthorized', 'Sign in to a server to continue.');
      // Presence arrives with the realtime `ready` frame (PR 3); a signed-in user is online meanwhile.
      const since = version;
      const wire = await api.call<WireUser>(origin, '/auth/me');
      if (stale(origin, since)) throw new ApiError('unauthorized', 'Sign in to a server to continue.');
      return directory.put(origin, wire, 'online', since);
    },
    async getUsers(ids) {
      // Plain ids come from mock data (e.g. a hard-coded friends list): there is nobody to show.
      ids.forEach((id) => untag(id));
      return ids.map((id) => users.get(id) ?? unknown(id));
    },
  };
}
