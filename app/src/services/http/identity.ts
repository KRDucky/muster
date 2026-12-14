import type { Id, User } from '@/types/models';
import type { IdentityService, RealtimeService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { notAvailable } from './notAvailable';
import { hostOf, originOf, tag, untag } from './scopedId';

/** The user fields every source carries: `/auth/me`, members lists, DM participants. */
export interface WireUser { id: string; username: string; displayName: string }

export interface UserDirectory {
  /** Records or refreshes someone; an empty username or no presence keeps what was known. */
  put(origin: string, wire: WireUser, presence?: User['presence']): User;
  get(id: Id): User | undefined;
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
export function createIdentity(api: ServerApi, realtime?: RealtimeService): IdentityService & { directory: UserDirectory } {
  const users = new Map<Id, User>();
  const directory: UserDirectory = {
    put(origin, wire, presence) {
      const id = tag(origin, wire.id);
      const known = users.get(id);
      const user: User = {
        id, handle: wire.username || known?.handle || '', instanceHost: hostOf(origin), displayName: wire.displayName,
        presence: presence ?? known?.presence ?? 'offline', activity: known?.activity ?? null,
      };
      users.set(user.id, user);
      return user;
    },
    get: (id) => users.get(id),
  };
  realtime?.subscribe((e) => {
    const known = e.type === 'presence.changed' ? users.get(e.userId) : undefined;
    if (known && e.type === 'presence.changed') users.set(known.id, { ...known, presence: e.presence });
  });

  return {
    ...notAvailable({ setPresence: async (_p: User['presence']) => {} }),
    directory,
    async me(serverId) {
      const origin = serverId ?? api.signedIn()[0];
      // Never ask a server without a session: the 401 would end its session again and notify again.
      if (!origin || !api.signedIn().includes(origin)) throw new ApiError('unauthorized', 'Sign in to a server to continue.');
      // Presence arrives with the realtime `ready` frame (PR 3); a signed-in user is online meanwhile.
      return directory.put(origin, await api.call<WireUser>(origin, '/auth/me'), 'online');
    },
    async getUsers(ids) {
      // Plain ids come from mock data (e.g. a hard-coded friends list): there is nobody to show.
      ids.forEach((id) => untag(id));
      return ids.map((id) => users.get(id) ?? unknown(id));
    },
  };
}
