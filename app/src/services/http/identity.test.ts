import { describe, expect, it, vi } from 'vitest';
import type { ServerApi } from './serverAccess';
import { createIdentity } from './identity';
import { tag } from './scopedId';
import type { RealtimeEvent, ServerConnectionService } from '../types';
import type { ServerConnectionState } from '@/types/capabilities';

const A = 'https://a.example';
const B = 'https://b.example:8443';

function fakeApi(signedIn: string[], me: Record<string, object>) {
  const call = vi.fn(async (origin: string, path: string) => {
    if (path === '/auth/me' && me[origin]) return me[origin];
    throw new Error(`unexpected ${origin}${path}`);
  });
  const api: ServerApi = { call: call as ServerApi['call'], signedIn: () => signedIn, unreachable: () => [] };
  return { api, call };
}

const kestrel = { id: 'u1', username: 'kestrel', displayName: 'Kestrel', isInstanceAdmin: false, bot: false };
const rook = { id: 'u9', username: 'rook', displayName: 'Rook', isInstanceAdmin: false, bot: false };

describe('identity per server', () => {
  it('is me on the primary server unless a server is named', async () => {
    const { api, call } = fakeApi([A, B], { [A]: kestrel, [B]: rook });
    const identity = createIdentity(api);
    expect(await identity.me()).toEqual({ id: tag(A, 'u1'), handle: 'kestrel', instanceHost: 'a.example', displayName: 'Kestrel', presence: 'online', activity: null });
    expect(await identity.me(B)).toMatchObject({ id: tag(B, 'u9'), instanceHost: 'b.example:8443' });
    expect(call.mock.calls.map(([o]) => o)).toEqual([A, B]);
  });

  it('asks to sign in when no server is signed in', async () => {
    const { api } = fakeApi([], {});
    await expect(createIdentity(api).me()).rejects.toMatchObject({ code: 'unauthorized' });
  });

  it('names known users and stands in for unknown ones without asking the server', async () => {
    const { api, call } = fakeApi([A], {});
    const identity = createIdentity(api);
    identity.directory.put(A, { id: 'u2', username: 'ash', displayName: 'Ash' });
    expect(await identity.getUsers([tag(A, 'u2'), tag(A, 'gone')])).toEqual([
      { id: tag(A, 'u2'), handle: 'ash', instanceHost: 'a.example', displayName: 'Ash', presence: 'offline', activity: null },
      { id: tag(A, 'gone'), handle: '', instanceHost: 'a.example', displayName: 'Unknown member', presence: 'offline', activity: null },
    ]);
    expect(call).not.toHaveBeenCalled();
  });

  it('remembers me in the directory', async () => {
    const { api } = fakeApi([A], { [A]: kestrel });
    const identity = createIdentity(api);
    await identity.me();
    expect(identity.directory.get(tag(A, 'u1'))?.displayName).toBe('Kestrel');
  });

  it('does not call a server that is not signed in when asked who I am there', async () => {
    const { api, call } = fakeApi([A], { [A]: kestrel, [B]: rook });
    await expect(createIdentity(api).me(B)).rejects.toMatchObject({ code: 'unauthorized' });
    expect(call).not.toHaveBeenCalled();
  });

  it('refuses ids that belong to no server instead of inventing people', async () => {
    const { api } = fakeApi([A], {});
    await expect(createIdentity(api).getUsers(['rook', tag(A, 'u2')])).rejects.toMatchObject({ code: 'invalid_id' });
  });

  it('uses a presence event that arrived before the person was first recorded', async () => {
    const { api } = fakeApi([A], {});
    let push: (e: RealtimeEvent) => void = () => undefined;
    const identity = createIdentity(api, { subscribe: (l) => { push = l; return () => undefined; }, state: () => 'online' });
    push({ type: 'presence.changed', userId: tag(A, 'u5'), presence: 'dnd' });
    expect(identity.directory.put(A, { id: 'u5', username: 'eve', displayName: 'Eve' }).presence).toBe('dnd');
  });

  it("forgets a server's people and their presence when its session ends, and keeps other servers'", async () => {
    const { api } = fakeApi([A, B], {});
    let push: (e: RealtimeEvent) => void = () => undefined;
    let changed: (origin: string, state: ServerConnectionState) => void = () => undefined;
    const identity = createIdentity(api, { subscribe: (l) => { push = l; return () => undefined; }, state: () => 'online' },
      { subscribe: (cb: typeof changed) => { changed = cb; return () => undefined; } } as unknown as ServerConnectionService);
    identity.directory.put(A, { id: 'u2', username: 'ash', displayName: 'Ash' });
    identity.directory.put(B, { id: 'u2', username: 'bea', displayName: 'Bea' });
    push({ type: 'presence.changed', userId: tag(A, 'u7'), presence: 'online' });
    changed(A, 'authenticated');
    expect(identity.directory.get(tag(A, 'u2'))).toBeDefined();
    changed(A, 'signed-out');
    expect(identity.directory.get(tag(A, 'u2'))).toBeUndefined();
    expect(identity.directory.get(tag(B, 'u2'))).toBeDefined();
    expect(identity.directory.put(A, { id: 'u7', username: 'g', displayName: 'G' }).presence).toBe('offline');
  });

  it('drops a who-am-I answer that was in flight when the session ended', async () => {
    let answer: (u: object) => void = () => undefined;
    const call = vi.fn(() => new Promise((resolve) => { answer = resolve; }));
    const api: ServerApi = { call: call as ServerApi['call'], signedIn: () => [A], unreachable: () => [] };
    let changed: (origin: string, state: ServerConnectionState) => void = () => undefined;
    const identity = createIdentity(api, undefined, { subscribe: (cb: typeof changed) => { changed = cb; return () => undefined; } } as unknown as ServerConnectionService);
    const asked = identity.me(A);
    changed(A, 'signed-out');
    answer(kestrel);
    await asked.catch(() => undefined);
    expect(identity.directory.get(tag(A, 'u1'))).toBeUndefined();
  });

  it('keeps the presence a realtime event reports', async () => {
    const { api } = fakeApi([A], {});
    let push: (e: RealtimeEvent) => void = () => undefined;
    const identity = createIdentity(api, { subscribe: (l) => { push = l; return () => undefined; }, state: () => 'online' });
    identity.directory.put(A, { id: 'u2', username: 'ash', displayName: 'Ash' });
    push({ type: 'presence.changed', userId: tag(A, 'u2'), presence: 'idle' });
    expect((await identity.getUsers([tag(A, 'u2')]))[0]?.presence).toBe('idle');
  });
});
