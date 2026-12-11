import { describe, expect, it, vi } from 'vitest';
import type { ServerConnectionService } from '../types';
import type { ServerApi } from './serverAccess';
import type { RequestOptions } from './client';
import { createCommunities } from './communities';
import { createIdentity } from './identity';
import { originOf, tag } from './scopedId';
import { ApiError } from './client';

const A = 'https://a.example';
const B = 'https://b.example';

type Routes = Record<string, unknown | (() => unknown)>;

/** A signed-in API over fixed routes per server; `null` routes table = the server is down. */
function fakeApi(servers: Record<string, Routes | null>, unreachable: string[] = []) {
  const calls: { origin: string; path: string; method: string; body?: unknown }[] = [];
  const call = vi.fn(async (origin: string, path: string, settings: RequestOptions = {}) => {
    const method = settings.method ?? 'GET';
    calls.push({ origin, path, method, body: settings.body });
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

const page = <T,>(items: T[]) => ({ items, nextCursor: null });
const me = (id: string) => ({ id, username: id, displayName: id.toUpperCase(), isInstanceAdmin: false, bot: false });
const community = (id: string, name: string, ownerId = 'u-owner') => ({
  id, name, tag: 'HGN', description: 'd', ownerId, status: 'active', recruitment: 'open', applicationQuestions: [],
  memberCount: 3, createdAt: '2026-12-01T00:00:00Z', deletesAt: null,
});
const channel = (id: string, extra: object = {}) => ({
  id, groupId: null, categoryId: null, type: 'text', name: id, topic: '', position: 0, archived: false, unreadCount: 2, mentionCount: 1, ...extra,
});
let serverChanged: (origin: string) => void = () => undefined;
const noServers = {
  list: async () => [],
  subscribe: (cb: (origin: string) => void) => { serverChanged = cb; return () => undefined; },
} as unknown as ServerConnectionService;

function setup(servers: Record<string, Routes | null>, unreachable: string[] = []) {
  const { api, calls } = fakeApi(servers, unreachable);
  const identity = createIdentity(api);
  const onLeftOut = vi.fn();
  const communities = createCommunities(api, identity.directory, noServers, onLeftOut);
  return { communities, identity, calls, onLeftOut };
}

/** Every key `id`, `*Id` and every entry of `*Ids` must name `origin`; server-address fields are exempt. */
function expectTagged(value: unknown, origin: string, path = '$'): void {
  if (Array.isArray(value)) { value.forEach((v, i) => expectTagged(v, origin, `${path}[${i}]`)); return; }
  if (typeof value !== 'object' || value === null) return;
  for (const [key, v] of Object.entries(value)) {
    if (key === 'instanceId') continue;
    if ((key === 'id' || key.endsWith('Id')) && typeof v === 'string') expect(originOf(v), `${path}.${key}`).toBe(origin);
    else if (key.endsWith('Ids') && Array.isArray(v)) v.forEach((id: unknown, i) => expect(originOf(String(id)), `${path}.${key}[${i}]`).toBe(origin));
    else expectTagged(v, origin, `${path}.${key}`);
  }
}

describe('communities from the real server', () => {
  it('merges communities from every signed-in server, and reports one that failed', async () => {
    const { communities, onLeftOut } = setup({
      [A]: { 'GET /auth/me': me('u1'), 'GET /communities': page([community('k2', 'Zulu', 'u1'), community('k1', 'alpha')]) },
      [B]: null,
    });
    const list = await communities.listMyCommunities();
    expect(list.map((c) => [c.name, c.instanceId, c.myRole, c.onlineCount])).toEqual([
      ['alpha', A, 'Member', null], ['Zulu', A, 'Owner', null],
    ]);
    expect(list[0]).toMatchObject({ id: tag(A, 'k1'), tag: 'HGN', description: 'd', memberCount: 3, recruitment: 'open' });
    expectTagged(list, A);
    expect(onLeftOut).toHaveBeenCalledWith('communities', [B]);
  });

  it('reports a server that was already unreachable when the list loaded', async () => {
    const { communities, onLeftOut } = setup({ [A]: { 'GET /auth/me': me('u1'), 'GET /communities': page([community('k1', 'One')]) } }, [B]);
    expect((await communities.listMyCommunities()).map((c) => c.instanceId)).toEqual([A]);
    expect(onLeftOut).toHaveBeenCalledWith('communities', [B]);
  });

  it('builds groups from groups, categories and channels, keeping community-wide and uncategorized channels', async () => {
    const { communities } = setup({
      [A]: {
        'GET /communities/k1/groups': page([{ id: 'g2', name: 'Arma', game: 'Arma 3', position: 2 }, { id: 'g1', name: 'SC', game: 'Star Citizen', position: 1 }]),
        'GET /communities/k1/categories': page([
          { id: 'cat1', groupId: null, name: 'General', position: 0 },
          { id: 'cat2', groupId: 'g1', name: 'Ops', position: 0 },
        ]),
        'GET /communities/k1/channels': page([
          channel('lobby', { categoryId: 'cat1', position: 1 }),
          channel('rules', { categoryId: 'cat1', position: 0, type: 'rules' }),
          channel('loose'),
          channel('ops', { groupId: 'g1', categoryId: 'cat2' }),
          channel('stray', { groupId: 'g2' }),
        ]),
        'GET /communities/k1/members': page([]),
      },
    });
    const groups = await communities.getGroups(tag(A, 'k1'));
    const k1 = tag(A, 'k1');
    expect(groups.map((g) => [g.id, g.name, g.game])).toEqual([
      [`${k1}#community`, 'Community', null], [tag(A, 'g1'), 'SC', 'Star Citizen'], [tag(A, 'g2'), 'Arma', 'Arma 3'],
    ]);
    expect(groups[0]!.categories).toEqual([
      { id: tag(A, 'cat1'), name: 'General', channelIds: [tag(A, 'rules'), tag(A, 'lobby')] },
      { id: `${k1}#community#uncategorized`, name: 'Channels', channelIds: [tag(A, 'loose')] },
    ]);
    expect(groups[1]!.categories).toEqual([{ id: tag(A, 'cat2'), name: 'Ops', channelIds: [tag(A, 'ops')] }]);
    expect(groups[2]!.categories).toEqual([{ id: `${tag(A, 'g2')}#uncategorized`, name: 'Channels', channelIds: [tag(A, 'stray')] }]);
    expect(groups.every((g) => g.communityId === k1)).toBe(true);
  });

  it('maps channels, drops unknown types and shows radio nets as voice for now', async () => {
    const { communities } = setup({
      [A]: { 'GET /communities/k1/channels': page([channel('t'), channel('n', { type: 'net' }), channel('x', { type: 'hologram' })]) },
    });
    const list = await communities.getChannels(tag(A, 'k1'));
    expect(list.map((c) => [c.id, c.type])).toEqual([[tag(A, 't'), 'text'], [tag(A, 'n'), 'voice']]);
    expect(list[0]).toMatchObject({ communityId: tag(A, 'k1'), groupId: null, categoryId: null, unreadCount: 2, mentionCount: 1, archived: false });
    expectTagged(list, A);
  });

  it('finds a channel it has not seen, asking only that channel\'s own server', async () => {
    const { communities, calls } = setup({
      [A]: {
        'GET /auth/me': me('u1'),
        'GET /communities': page([community('k1', 'One'), community('k2', 'Two')]),
        'GET /communities/k1/channels': page([channel('c1')]),
        'GET /communities/k2/channels': page([channel('c9')]),
      },
      [B]: { 'GET /communities': page([]) },
    });
    expect(await communities.getChannel(tag(A, 'c9'))).toMatchObject({ id: tag(A, 'c9'), communityId: tag(A, 'k2') });
    expect(calls.every((c) => c.origin === A)).toBe(true);
    await expect(communities.getChannel(tag(A, 'nope'))).rejects.toMatchObject({ code: 'not_found' });
  });

  it('fills the user directory from the members list', async () => {
    const { communities, identity } = setup({
      [A]: {
        'GET /communities/k1/groups': page([]), 'GET /communities/k1/categories': page([]), 'GET /communities/k1/channels': page([]),
        'GET /communities/k1/members': page([{ userId: 'u7', username: 'ash', displayName: 'Ash', bot: false, nickname: null, roleIds: [], joinedAt: '2026-12-01T00:00:00Z' }]),
      },
    });
    await communities.getGroups(tag(A, 'k1'));
    expect((await identity.getUsers([tag(A, 'u7')]))[0]).toMatchObject({ displayName: 'Ash', handle: 'ash' });
  });

  it('marks a channel read on its own server', async () => {
    const { communities, calls } = setup({ [A]: { 'POST /channels/c1/read': undefined } });
    await communities.markRead(tag(A, 'c1'));
    expect(calls).toEqual([{ origin: A, path: '/channels/c1/read', method: 'POST', body: undefined }]);
  });

  it('refuses plain ids before calling any server', async () => {
    const { communities, calls } = setup({ [A]: {} });
    await expect(communities.getChannels('plain')).rejects.toMatchObject({ code: 'invalid_id' });
    expect(calls).toEqual([]);
  });

  it('creates a community on the chosen server', async () => {
    const { communities, calls } = setup({ [A]: { 'GET /auth/me': me('u1'), 'POST /communities': community('k5', 'New', 'u1') } });
    const made = await communities.createCommunity(A, { name: 'New', tag: 'nw', description: '' });
    expect(made).toMatchObject({ id: tag(A, 'k5'), instanceId: A, myRole: 'Owner' });
    expect(calls.find((c) => c.method === 'POST')).toMatchObject({ path: '/communities', body: { name: 'New', tag: 'nw', description: '' } });
  });

  it('makes an invite link on the community\'s own server', async () => {
    const { communities, calls } = setup({ [A]: { 'POST /communities/k1/invites': { id: 'i1', code: 'AbC123', maxUses: 5, expiresAt: null } } });
    expect(await communities.createInvite(tag(A, 'k1'), { maxUses: 5, expiresInHours: 24 })).toEqual({ code: 'AbC123', link: `${A}/invite/AbC123` });
    expect(calls[0]).toMatchObject({ body: { maxUses: 5, expiresInHours: 24 } });
  });

  it('joins by link on the link\'s server, or by code on the chosen one', async () => {
    const { communities, calls } = setup({
      [A]: { 'GET /auth/me': me('u1'), 'POST /communities/join': community('k1', 'One') },
      [B]: { 'GET /auth/me': me('u2'), 'POST /communities/join': community('k2', 'Two') },
    });
    expect(await communities.joinByInvite(`${B}/invite/AbC123`)).toMatchObject({ id: tag(B, 'k2'), instanceId: B });
    expect(calls.find((c) => c.method === 'POST')).toMatchObject({ origin: B, body: { code: 'AbC123' } });
    expect(await communities.joinByInvite('ZzZ999', A)).toMatchObject({ id: tag(A, 'k1') });
  });

  it('will not send an invite anywhere else when its server is not signed in', async () => {
    const { communities, calls } = setup({ [A]: {} });
    await expect(communities.joinByInvite('https://c.example/invite/AbC123')).rejects.toMatchObject({ code: 'not_signed_in', message: 'Sign in to c.example first, then open the invite again.' });
    await expect(communities.joinByInvite('AbC123')).rejects.toMatchObject({ code: 'invalid_invite' });
    await expect(communities.joinByInvite('not an invite', A)).rejects.toMatchObject({ code: 'invalid_invite' });
    expect(calls).toEqual([]);
  });

  it('explains an invite the server does not know', async () => {
    const { communities } = setup({ [A]: { 'POST /communities/join': () => { throw new ApiError('not_found', 'Not found', 404); } } });
    await expect(communities.joinByInvite('AbC123', A)).rejects.toMatchObject({ code: 'invite_invalid', message: 'This invite is unknown, used up, expired or revoked.' });
  });

  it('forgets who I am on a server when its session changes, so another account sees its own role', async () => {
    let who = 'u1';
    const { communities } = setup({ [A]: { 'GET /auth/me': () => me(who), 'GET /communities': page([community('k1', 'One', 'u1')]) } });
    expect((await communities.listMyCommunities())[0]?.myRole).toBe('Owner');
    who = 'u2';
    serverChanged(A);
    expect((await communities.listMyCommunities())[0]?.myRole).toBe('Member');
  });
});
