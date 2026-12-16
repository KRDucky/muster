import { describe, expect, it, vi } from 'vitest';
import type { RealtimeEvent, ServerConnectionService } from '../types';
import { createCommunities } from './communities';
import { createIdentity } from './identity';
import { originOf, tag } from './scopedId';
import { ApiError } from './client';
import { fakeApi, me, page, type Routes } from './fakeApi.testutil';

const A = 'https://a.example';
const B = 'https://b.example';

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

  it('carries the community and group icons as tagged ids', async () => {
    const { communities } = setup({
      [A]: {
        'GET /auth/me': me('u1'),
        'GET /communities': page([{ ...community('k1', 'alpha'), iconId: 'i1' }, community('k2', 'bravo')]),
        'GET /communities/k1/groups': page([{ id: 'g1', name: 'SC', game: 'Star Citizen', position: 1, iconId: 'i2' }, { id: 'g2', name: 'Arma', game: null, position: 2, iconId: null }]),
        'GET /communities/k1/categories': page([]),
        'GET /communities/k1/channels': page([]),
        'GET /communities/k1/members': page([]),
      },
    });
    const list = await communities.listMyCommunities();
    expect(list.map((c) => c.iconId)).toEqual([tag(A, 'i1'), null]);
    const groups = await communities.getGroups(tag(A, 'k1'));
    expect(groups.map((g) => g.iconId ?? null)).toEqual([null, tag(A, 'i2'), null]);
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

  it("shows a channel filed under another group's category as loose in its own group", async () => {
    const { communities } = setup({
      [A]: {
        'GET /communities/k1/groups': page([{ id: 'g1', name: 'SC', game: 'Star Citizen', position: 1 }]),
        'GET /communities/k1/categories': page([{ id: 'cat2', groupId: 'g1', name: 'Ops', position: 0 }]),
        'GET /communities/k1/channels': page([channel('misfiled', { categoryId: 'cat2' })]),
        'GET /communities/k1/members': page([]),
      },
    });
    const groups = await communities.getGroups(tag(A, 'k1'));
    expect(groups[0]!.categories).toEqual([{ id: `${tag(A, 'k1')}#community#uncategorized`, name: 'Channels', channelIds: [tag(A, 'misfiled')] }]);
    expect(groups[1]!.categories).toEqual([{ id: tag(A, 'cat2'), name: 'Ops', channelIds: [] }]);
  });

  it('maps channels, keeps radio nets as nets, and drops unknown types', async () => {
    const { communities } = setup({
      [A]: { 'GET /communities/k1/channels': page([channel('t'), channel('n', { type: 'net' }), channel('x', { type: 'hologram' })]) },
    });
    const list = await communities.getChannels(tag(A, 'k1'));
    expect(list.map((c) => [c.id, c.type])).toEqual([[tag(A, 't'), 'text'], [tag(A, 'n'), 'net']]);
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

  it('reads a community\'s channels once when its groups and channels load together', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/groups': page([]), 'GET /communities/k1/categories': page([]),
      'GET /communities/k1/channels': page([channel('c1')]), 'GET /communities/k1/members': page([]),
    } });
    const k1 = tag(A, 'k1');
    const [groups, channels] = await Promise.all([communities.getGroups(k1), communities.getChannels(k1)]);
    expect(groups[0]!.categories[0]!.channelIds).toEqual([tag(A, 'c1')]);
    expect(channels.map((c) => c.id)).toEqual([tag(A, 'c1')]);
    expect(calls.filter((c) => c.path === '/communities/k1/channels')).toHaveLength(1);
    // Only requests in flight are shared: a later read asks again.
    await communities.getChannels(k1);
    expect(calls.filter((c) => c.path === '/communities/k1/channels')).toHaveLength(2);
  });

  it('looks up several unseen channels on one server with one conversation list', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /auth/me': me('u1'), 'GET /communities': page([community('k1', 'One')]),
      'GET /communities/k1/channels': page([channel('c1'), channel('c2')]), 'GET /direct-channels': page([]),
    } });
    await Promise.all([communities.getChannel(tag(A, 'c1')), communities.getChannel(tag(A, 'c2'))]);
    expect(calls.filter((c) => c.path === '/direct-channels')).toHaveLength(1);
  });

  it('forgets a channel once its community\'s list no longer has it (deleted by someone else)', async () => {
    let listed = [channel('c1'), channel('c2')];
    const { communities } = setup({ [A]: {
      'GET /auth/me': me('u1'), 'GET /communities': page([community('k1', 'One')]), 'GET /direct-channels': page([]),
      'GET /communities/k1/channels': () => page(listed),
    } });
    await communities.getChannels(tag(A, 'k1'));
    listed = [channel('c2')];
    await communities.getChannels(tag(A, 'k1'));
    await expect(communities.getChannel(tag(A, 'c1'))).rejects.toMatchObject({ code: 'not_found' });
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
    // The server only takes JSON here: an empty body is refused with 415.
    expect(calls).toMatchObject([{ origin: A, path: '/channels/c1/read', method: 'POST' }]);
    expect(calls[0]?.body).toStrictEqual({});
    expect(calls).toHaveLength(1);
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

  it('sends the starter kind when creating', async () => {
    const { communities, calls } = setup({ [A]: { 'GET /auth/me': me('u1'), 'POST /communities': community('k6', 'Unit', 'u1') } });
    await communities.createCommunity(A, { name: 'Unit', tag: 'u', description: '', kind: 'milsim' });
    expect(calls.find((c) => c.method === 'POST')).toMatchObject({ body: { name: 'Unit', tag: 'u', description: '', kind: 'milsim' } });
  });

  it('lists the server\'s starter kinds, dropping channel types this client does not know', async () => {
    const { communities } = setup({ [A]: { 'GET /communities/kinds': { items: [
      { id: 'friends', name: 'Friends', summary: 'Chat, voice, media', categories: [
        { name: 'Hangout', channels: [{ type: 'text', name: 'general' }, { type: 'hologram', name: 'odd' }, { type: 'net', name: 'command net' }] },
      ] },
      { id: 'blank', name: 'Blank', summary: 'Start empty', categories: [] },
      { name: 'no id' },
    ] } } });
    expect(await communities.listKinds(A)).toEqual([
      { id: 'friends', name: 'Friends', summary: 'Chat, voice, media', categories: [
        { name: 'Hangout', channels: [{ type: 'text', name: 'general' }, { type: 'net', name: 'command net' }] },
      ] },
      { id: 'blank', name: 'Blank', summary: 'Start empty', categories: [] },
    ]);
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

  it('previews an invite without signing in', async () => {
    const preview = { communityName: 'Weekend Wing', communityTag: 'WW', serverName: 'Muster', registration: 'application', usable: true };
    const { communities, calls } = setup({ [A]: { 'GET /invites/AbC123': preview } });
    expect(await communities.previewInvite(A, 'AbC123')).toEqual(preview);
    expect(calls[0]?.settings).toMatchObject({ auth: false });
  });

  it('says an unknown invite is unknown', async () => {
    const { communities } = setup({ [A]: { 'GET /invites/AbC123': new ApiError('not_found', 'Not found', 404) } });
    await expect(communities.previewInvite(A, 'AbC123')).rejects.toMatchObject({ code: 'invite_invalid' });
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

describe('structure', () => {
  const k1 = tag(A, 'k1');
  const wide = `${k1}#community`;

  it('creates a channel last in its category, with wire ids', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/channels': page([channel('a', { categoryId: 'cat1', position: 0 }), channel('b', { categoryId: 'cat1', position: 3 }), channel('c', { position: 9 })]),
      'POST /communities/k1/channels': channel('new', { categoryId: 'cat1', position: 4, name: 'general' }),
    } });
    const created = await communities.createChannel(k1, { name: 'general', type: 'text', groupId: wide, categoryId: tag(A, 'cat1') });
    expect(calls.find((c) => c.method === 'POST')?.body).toEqual({ type: 'text', name: 'general', topic: '', groupId: null, categoryId: 'cat1', position: 4 });
    expect(created.id).toBe(tag(A, 'new'));
    expect(created.communityId).toBe(k1);
  });

  it('maps the community pseudo-group and uncategorized to null', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/channels': page([]),
      'POST /communities/k1/channels': channel('new'),
    } });
    await communities.createChannel(k1, { name: 'x', type: 'announcement', groupId: wide, categoryId: `${wide}#uncategorized` });
    expect(calls.find((c) => c.method === 'POST')?.body).toEqual({ type: 'announcement', name: 'x', topic: '', groupId: null, categoryId: null, position: 0 });
    expect(calls.every((c) => !c.path.includes('#'))).toBe(true);
  });

  it('places a game-group channel among that group only', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/channels': page([channel('a', { position: 7 }), channel('b', { groupId: 'g1', position: 1 })]),
      'POST /communities/k1/channels': channel('new', { groupId: 'g1' }),
    } });
    await communities.createChannel(k1, { name: 'x', type: 'text', groupId: tag(A, 'g1'), categoryId: null });
    expect(calls.find((c) => c.method === 'POST')?.body).toMatchObject({ groupId: 'g1', categoryId: null, position: 2 });
  });

  it('refuses a place on another server', async () => {
    const { communities } = setup({ [A]: {} });
    await expect(communities.createChannel(k1, { name: 'x', type: 'text', groupId: tag(B, 'g1'), categoryId: null })).rejects.toMatchObject({ code: 'invalid_id' });
  });

  it('archives by sending the whole channel back', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/channels/c1': channel('c1', { topic: 't', categoryId: 'cat1', position: 5 }),
      'PUT /communities/k1/channels/c1': channel('c1', { topic: 't', categoryId: 'cat1', position: 5, archived: true }),
    } });
    const updated = await communities.updateChannel(k1, tag(A, 'c1'), { archived: true });
    expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ name: 'c1', topic: 't', categoryId: 'cat1', position: 5, archived: true });
    expect(updated.archived).toBe(true);
  });

  it('sends a channel voice quality only when it changes, and maps it', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/channels/c1': channel('c1', { type: 'voice', voiceQuality: 'low' }),
      'PUT /communities/k1/channels/c1': channel('c1', { type: 'voice', voiceQuality: null }),
    } });
    await communities.updateChannel(k1, tag(A, 'c1'), { name: 'ops' });
    expect(calls.find((c) => c.method === 'PUT')?.body).not.toHaveProperty('voiceQuality');
    const updated = await communities.updateChannel(k1, tag(A, 'c1'), { voiceQuality: null });
    expect(calls.filter((c) => c.method === 'PUT')[1]?.body).toMatchObject({ voiceQuality: null });
    expect(updated.voiceQuality).toBeNull();
  });

  it('sets the community voice quality, sending the rest back', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1': community('k1', 'Hogan'),
      'PUT /communities/k1': { ...community('k1', 'Hogan'), voiceQuality: 'studio' },
    } });
    const updated = await communities.setVoiceQuality(k1, 'studio');
    expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ name: 'Hogan', tag: 'HGN', description: 'd', voiceQuality: 'studio' });
    expect(updated.voiceQuality).toBe('studio');
  });

  it('moves a channel out of its category', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/channels/c1': channel('c1', { categoryId: 'cat1', position: 2 }),
      'PUT /communities/k1/channels/c1': channel('c1'),
    } });
    await communities.updateChannel(k1, tag(A, 'c1'), { name: 'renamed', categoryId: `${wide}#uncategorized` });
    expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ name: 'renamed', topic: '', categoryId: null, position: 2, archived: false });
  });

  it('deletes channels, categories and groups by wire id', async () => {
    const { communities, calls } = setup({ [A]: {
      'DELETE /communities/k1/channels/c1': null, 'DELETE /communities/k1/categories/cat1': null, 'DELETE /communities/k1/groups/g1': null,
    } });
    await communities.deleteChannel(k1, tag(A, 'c1'));
    await communities.deleteCategory(k1, tag(A, 'cat1'));
    await communities.deleteGroup(k1, tag(A, 'g1'));
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
      'DELETE /communities/k1/channels/c1', 'DELETE /communities/k1/categories/cat1', 'DELETE /communities/k1/groups/g1',
    ]);
  });

  it('forgets deleted channels, and a deleted group\'s channels', async () => {
    let listed = [channel('c1'), channel('c2', { groupId: 'g1' }), channel('c3')];
    const { communities, calls } = setup({ [A]: {
      'GET /auth/me': me('u1'), 'GET /communities': page([community('k1', 'One')]), 'GET /direct-channels': page([]),
      'GET /communities/k1/channels': () => page(listed),
      'DELETE /communities/k1/channels/c1': null, 'DELETE /communities/k1/groups/g1': null,
    } });
    await communities.getChannels(k1);
    await communities.deleteChannel(k1, tag(A, 'c1'));
    await communities.deleteGroup(k1, tag(A, 'g1'));
    listed = [channel('c3')];
    const before = calls.length;
    await expect(communities.getChannel(tag(A, 'c1'))).rejects.toMatchObject({ code: 'not_found' });
    await expect(communities.getChannel(tag(A, 'c2'))).rejects.toMatchObject({ code: 'not_found' });
    expect(calls.length).toBeGreaterThan(before);
    // Channels elsewhere stay known.
    const asked = calls.length;
    expect((await communities.getChannel(tag(A, 'c3'))).id).toBe(tag(A, 'c3'));
    expect(calls.length).toBe(asked);
  });

  it('creates a category last in its group', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/categories': page([{ id: 'x', groupId: null, name: 'X', position: 4 }, { id: 'y', groupId: 'g1', name: 'Y', position: 8 }]),
      'POST /communities/k1/categories': { id: 'cat9', groupId: null, name: 'Ops', position: 5 },
    } });
    const created = await communities.createCategory(k1, { name: 'Ops', groupId: wide });
    expect(calls.find((c) => c.method === 'POST')?.body).toEqual({ name: 'Ops', groupId: null, position: 5 });
    expect(created).toEqual({ id: tag(A, 'cat9'), name: 'Ops', channelIds: [] });
  });

  it('renames a category keeping its position', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/categories': page([{ id: 'cat1', groupId: null, name: 'Old', position: 3 }]),
      'PUT /communities/k1/categories/cat1': { id: 'cat1', groupId: null, name: 'New', position: 3 },
    } });
    await communities.renameCategory(k1, tag(A, 'cat1'), 'New');
    expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ name: 'New', position: 3 });
  });

  it('updateChannel sends a new position', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/channels/c1': channel('c1', { categoryId: 'cat1', position: 2 }),
      'PUT /communities/k1/channels/c1': channel('c1', { categoryId: 'cat1', position: 0 }),
    } });
    await communities.updateChannel(k1, tag(A, 'c1'), { position: 0 });
    expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ name: 'c1', topic: '', categoryId: 'cat1', position: 0, archived: false });
  });

  it('moveCategory keeps the name and sends the position', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/categories': page([{ id: 'cat1', groupId: null, name: 'Strategy', position: 3 }]),
      'PUT /communities/k1/categories/cat1': { id: 'cat1', groupId: null, name: 'Strategy', position: 0 },
    } });
    await communities.moveCategory(k1, tag(A, 'cat1'), 0);
    expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ name: 'Strategy', position: 0 });
  });

  it('creates a game group last, and updates one keeping its position', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/groups': page([{ id: 'g1', name: 'SC', game: 'Star Citizen', position: 2 }]),
      'POST /communities/k1/groups': { id: 'g2', name: 'Arma', game: 'Arma 3', position: 3 },
      'PUT /communities/k1/groups/g1': { id: 'g1', name: 'SC Ops', game: 'Star Citizen', position: 2 },
    } });
    const g = await communities.createGroup(k1, { name: 'Arma', game: 'Arma 3' });
    expect(calls.find((c) => c.method === 'POST')?.body).toEqual({ name: 'Arma', game: 'Arma 3', position: 3 });
    expect(g).toEqual({ id: tag(A, 'g2'), communityId: k1, name: 'Arma', game: 'Arma 3', categories: [] });
    await communities.updateGroup(k1, tag(A, 'g1'), { name: 'SC Ops', game: 'Star Citizen' });
    expect(calls.find((c) => c.method === 'PUT')?.body).toEqual({ name: 'SC Ops', game: 'Star Citizen', position: 2 });
  });

  it('never asks for a position past the server limit', async () => {
    const { communities, calls } = setup({ [A]: {
      'GET /communities/k1/channels': page([channel('a', { position: 10000 })]),
      'POST /communities/k1/channels': channel('new'),
    } });
    await communities.createChannel(tag(A, 'k1'), { name: 'x', type: 'text', groupId: null, categoryId: null });
    expect(calls.find((c) => c.method === 'POST')?.body).toMatchObject({ position: 10000 });
  });
});

describe('direct messages and members', () => {
  const dm = (id: string, other: string, name: string, extra: object = {}) => ({
    id, communityId: null, groupId: null, categoryId: null, type: 'dm', name, topic: '', position: 0, archived: false,
    unreadCount: 1, mentionCount: 1, participantIds: ['u1', other], ...extra,
  });

  it('merges direct channels from every server, newest first per server, tagging participants', async () => {
    const { communities, identity } = setup({
      [A]: { 'GET /auth/me': me('u1'), 'GET /direct-channels': page([dm('d2', 'u2', 'Bob'), dm('d1', 'u3', 'Cy')]) },
      [B]: { 'GET /auth/me': me('u1'), 'GET /direct-channels': page([dm('d9', 'u7', 'Dee')]) },
    });
    const list = await communities.listDirectChannels();
    expect(list.map((c) => c.id)).toEqual([tag(A, 'd2'), tag(A, 'd1'), tag(B, 'd9')]);
    expect(list[0]).toMatchObject({ type: 'dm', communityId: null, name: 'Bob', participantIds: [tag(A, 'u1'), tag(A, 'u2')], unreadCount: 1 });
    list.forEach((c) => expectTagged(c, originOf(c.id)!));
    expect((await identity.getUsers([tag(A, 'u2')]))[0]?.displayName).toBe('Bob');
  });

  it('learns the other participant\'s name from the list without making it their handle, and picks up renames', async () => {
    let name = 'Bob';
    const { communities, identity } = setup({ [A]: {
      'GET /auth/me': me('u1'), 'GET /direct-channels': () => page([dm('d2', 'u2', name)]),
      'GET /communities/k1/members': page([{ userId: 'u2', username: 'bob', displayName: 'Bob' }]),
    } });
    await communities.listDirectChannels();
    expect((await identity.getUsers([tag(A, 'u2')]))[0]).toMatchObject({ displayName: 'Bob', handle: '' });
    await communities.listMembers(tag(A, 'k1'));
    name = 'Robert';
    await communities.listDirectChannels();
    expect((await identity.getUsers([tag(A, 'u2')]))[0]).toMatchObject({ displayName: 'Robert', handle: 'bob' });
  });

  it('keeps nothing from a read in flight when the session ends, and never hands it to the next account', async () => {
    const listeners: ((origin: string, state: string) => void)[] = [];
    const servers = { list: async () => [], subscribe: (cb: (origin: string, state: string) => void) => { listeners.push(cb); return () => undefined; } } as unknown as ServerConnectionService;
    let release: () => void = () => undefined;
    const gate = new Promise<void>((r) => { release = r; });
    let reads = 0;
    const { api } = fakeApi({ [A]: {
      'GET /auth/me': me('u1'), 'GET /communities': page([]),
      'GET /direct-channels': () => (++reads === 1 ? gate.then(() => page([dm('d2', 'u2', 'Bob')])) : page([])),
    } });
    const identity = createIdentity(api, undefined, servers);
    const communities = createCommunities(api, identity.directory, servers, vi.fn());
    const before = communities.listDirectChannels();
    await Promise.resolve();
    listeners.forEach((l) => l(A, 'signed-out'));
    const after = communities.listDirectChannels();
    release();
    // The old account's list is never returned either.
    expect(await before.catch(() => [])).toEqual([]);
    expect(await after).toEqual([]);
    expect(identity.directory.get(tag(A, 'u2'))).toBeUndefined();
    await expect(communities.getChannel(tag(A, 'd2'))).rejects.toMatchObject({ code: 'not_found' });
  });

  it('never returns a read that was in flight when the session ended; a reconnect is no new session', async () => {
    const listeners: ((origin: string, state: string) => void)[] = [];
    const servers = { list: async () => [], subscribe: (cb: (origin: string, state: string) => void) => { listeners.push(cb); return () => undefined; } } as unknown as ServerConnectionService;
    let release: () => void = () => undefined;
    const { api } = fakeApi({ [A]: { 'GET /communities/k1/channels': () => new Promise((r) => { release = () => r(page([channel('c1')])); }) } });
    const identity = createIdentity(api, undefined, servers);
    const communities = createCommunities(api, identity.directory, servers, vi.fn());
    const across = communities.getChannels(tag(A, 'k1'));
    await Promise.resolve();
    listeners.forEach((l) => l(A, 'unreachable'));
    listeners.forEach((l) => l(A, 'authenticated'));
    release();
    expect((await across).map((c) => c.id)).toEqual([tag(A, 'c1')]);
    const ended = communities.getChannels(tag(A, 'k1'));
    await Promise.resolve();
    listeners.forEach((l) => l(A, 'signed-out'));
    release();
    await expect(ended).rejects.toMatchObject({ code: 'unauthorized' });
  });

  it('never lists the communities of a session that ended while the list was in flight', async () => {
    const listeners: ((origin: string, state: string) => void)[] = [];
    const servers = { list: async () => [], subscribe: (cb: (origin: string, state: string) => void) => { listeners.push(cb); return () => undefined; } } as unknown as ServerConnectionService;
    let release: () => void = () => undefined;
    let hold = false;
    const { api } = fakeApi({ [A]: { 'GET /auth/me': me('u1'), 'GET /communities': () => hold ? new Promise((r) => { release = () => r(page([community('k1', 'Ops')])); }) : page([community('k1', 'Ops')]) } });
    const identity = createIdentity(api, undefined, servers);
    const communities = createCommunities(api, identity.directory, servers, vi.fn());
    // Who I am is known already, so only the list itself is in flight.
    expect(await communities.listMyCommunities()).toHaveLength(1);
    hold = true;
    const listed = communities.listMyCommunities();
    await Promise.resolve();
    listeners.forEach((l) => l(A, 'signed-out'));
    release();
    // Its only server's answer is stale: nothing comes back, as for every other read.
    await expect(listed).rejects.toMatchObject({ code: 'unauthorized' });
  });

  it('lists members when the presence reply is not a list', async () => {
    for (const reply of [null, { items: null }, { items: 'x' }]) {
      const { communities } = setup({ [A]: {
        'GET /communities/k1/members': page([{ userId: 'u2', username: 'bob', displayName: 'Bob' }]),
        'GET /communities/k1/presence': reply,
      } });
      expect((await communities.listMembers(tag(A, 'k1'))).map((u) => u.displayName)).toEqual(['Bob']);
    }
  });

  it('labels nobody when it cannot tell which participant I am', async () => {
    const { communities, identity } = setup({ [A]: { 'GET /auth/me': new Error('down'), 'GET /direct-channels': page([dm('d2', 'u2', 'Bob')]) } });
    expect((await communities.listDirectChannels()).map((c) => c.name)).toEqual(['Bob']);
    // Without my id, u1 (me) could have been labelled "Bob".
    expect((await identity.getUsers([tag(A, 'u1'), tag(A, 'u2')])).map((u) => u.displayName)).toEqual(['Unknown member', 'Unknown member']);
  });

  it('reports a server whose DM list failed', async () => {
    const { communities, onLeftOut } = setup({ [A]: { 'GET /auth/me': me('u1'), 'GET /direct-channels': page([]) }, [B]: null });
    expect(await communities.listDirectChannels()).toEqual([]);
    expect(onLeftOut).toHaveBeenCalledWith('dms', [B]);
  });

  it('opens a conversation by wire user id and caches it', async () => {
    const { communities, calls } = setup({ [A]: { 'GET /auth/me': me('u1'), 'POST /direct-channels': dm('d5', 'u2', 'Bob') } });
    const opened = await communities.openDirect(A, tag(A, 'u2'));
    expect(calls.find((c) => c.method === 'POST')).toMatchObject({ origin: A, path: '/direct-channels', body: { userId: 'u2' } });
    expect(opened.id).toBe(tag(A, 'd5'));
    expect(await communities.getChannel(tag(A, 'd5'))).toEqual(opened);
  });

  it('refuses opening a DM with a user of another server', async () => {
    const { communities } = setup({ [A]: {} });
    await expect(communities.openDirect(A, tag(B, 'u2'))).rejects.toMatchObject({ code: 'invalid_id' });
  });

  it("finds a DM channel by id from that server's DM list", async () => {
    const { communities } = setup({ [A]: { 'GET /auth/me': me('u1'), 'GET /communities': page([]), 'GET /direct-channels': page([dm('d3', 'u2', 'Bob')]) } });
    expect((await communities.getChannel(tag(A, 'd3'))).name).toBe('Bob');
  });

  it('lists members as users and fills the directory', async () => {
    const { communities, identity } = setup({ [A]: { 'GET /communities/k1/members': page([{ userId: 'u2', username: 'bob', displayName: 'Bob' }]) } });
    const members = await communities.listMembers(tag(A, 'k1'));
    expect(members).toEqual([expect.objectContaining({ id: tag(A, 'u2'), handle: 'bob', displayName: 'Bob' })]);
    expect((await identity.getUsers([tag(A, 'u2')]))[0]?.handle).toBe('bob');
  });

  it('keeps what it knows of presence when the members list is read again', async () => {
    const { communities, identity } = setup({ [A]: {
      'GET /auth/me': me('u2'), 'GET /communities/k1/members': page([{ userId: 'u2', username: 'u2', displayName: 'U2' }, { userId: 'u3', username: 'cy', displayName: 'Cy' }]),
    } });
    await identity.me(A);
    const members = await communities.listMembers(tag(A, 'k1'));
    expect(members.map((m) => m.presence)).toEqual(['online', 'offline']);
  });

  it('keeps a presence change that arrives while the members list is being read', async () => {
    let push: (e: RealtimeEvent) => void = () => undefined;
    const { api } = fakeApi({ [A]: {
      'GET /communities/k1/members': page([{ userId: 'u2', username: 'bob', displayName: 'Bob' }]),
      // Bob comes online after the server took this snapshot, before it reached me.
      'GET /communities/k1/presence': () => { push({ type: 'presence.changed', userId: tag(A, 'u2'), presence: 'online' }); return { items: [] }; },
    } });
    const identity = createIdentity(api, { subscribe: (l) => { push = l; return () => undefined; }, state: () => 'online' });
    const communities = createCommunities(api, identity.directory, noServers, vi.fn());
    const members = await communities.listMembers(tag(A, 'k1'));
    expect(members.map((m) => m.presence)).toEqual(['online']);
  });

  it("seeds members' presence from the community's presence list", async () => {
    const { communities } = setup({ [A]: {
      'GET /communities/k1/members': page([{ userId: 'u2', username: 'bob', displayName: 'Bob' }, { userId: 'u3', username: 'cy', displayName: 'Cy' }]),
      'GET /communities/k1/presence': { items: [{ userId: 'u2', presence: 'dnd' }] },
    } });
    const members = await communities.listMembers(tag(A, 'k1'));
    expect(members.map((m) => m.presence)).toEqual(['dnd', 'offline']);
  });

  it('reads my permissions in a community; the owner holds every one', async () => {
    const { communities } = setup({ [A]: {
      'GET /communities/k1': { ...community('k1', 'Wing'), isOwner: false, permissions: ['channels.view', 'documents.edit'] },
      'GET /communities/k2': { ...community('k2', 'Mine'), isOwner: true, permissions: [] },
    } });
    expect(await communities.getMyPermissions(tag(A, 'k1'))).toEqual(['channels.view', 'documents.edit']);
    expect(await communities.getMyPermissions(tag(A, 'k2'))).toEqual(['*']);
  });
});
