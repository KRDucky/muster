import { describe, expect, it } from 'vitest';
import { createMockServices } from './mockServices';

describe('mock communities', () => {
  it('creates a community, invites to it, and joins it by the link', async () => {
    const { communities } = createMockServices();
    const [server] = await communities.listInstances();
    const made = await communities.createCommunity(server!.id, { name: 'Test Wing', tag: 'tw', description: '' });
    expect(made).toMatchObject({ name: 'Test Wing', tag: 'TW', myRole: 'Owner', instanceId: server!.id });
    const { link } = await communities.createInvite(made.id, { maxUses: 1, expiresInHours: 24 });
    expect(await communities.joinByInvite(link)).toMatchObject({ id: made.id });
    await expect(communities.joinByInvite('https://x.example/invite/nope1')).rejects.toThrow('unknown, used up, expired or revoked');
  });

  it('keeps a voice quality per community: existing ones at broadcast, new ones at standard', async () => {
    const { communities, servers } = createMockServices();
    const [server] = await communities.listInstances();
    const vgc = (await communities.listMyCommunities()).find((c) => c.id === 'vgc');
    expect(vgc?.voiceQuality).toBe('broadcast');
    const made = await communities.createCommunity(server!.id, { name: 'Quiet', tag: 'qt', description: '' });
    expect(made.voiceQuality).toBe('standard');
    expect((await communities.setVoiceQuality(made.id, 'studio')).voiceQuality).toBe('studio');
    expect(await servers.testConnection(server!.id)).toMatchObject({ uploadKbps: 20000, rttMs: 40 });
  });

  it('lays out a starter kind and lists the kinds like the server', async () => {
    const { communities } = createMockServices();
    const [server] = await communities.listInstances();
    const kinds = await communities.listKinds(server!.id);
    expect(kinds.map((k) => k.id)).toEqual(['milsim', 'clan', 'friends', 'creator', 'blank']);
    const made = await communities.createCommunity(server!.id, { name: 'Pals', tag: 'pl', description: '', kind: 'friends' });
    const channels = await communities.getChannels(made.id);
    expect(channels.map((c) => [c.type, c.name])).toEqual([['text', 'general'], ['media', 'media'], ['voice', 'hangout']]);
  });

  it("lists a community's members: only me in one I just made", async () => {
    const { communities } = createMockServices();
    const [server] = await communities.listInstances();
    const made = await communities.createCommunity(server!.id, { name: 'Solo', tag: 'so', description: '' });
    expect((await communities.listMembers(made.id)).map((u) => u.id)).toEqual(['kestrel']);
    expect((await communities.listMembers('vgc')).length).toBeGreaterThan(1);
    await expect(communities.listMembers('nowhere')).rejects.toThrow('not found');
  });

  it("moves a channel taken out of its category, or whose category is deleted, to its group's loose channels", async () => {
    const { communities } = createMockServices();
    const [server] = await communities.listInstances();
    const made = await communities.createCommunity(server!.id, { name: 'Pals', tag: 'pl', description: '', kind: 'friends' });
    const [general, media] = await communities.getChannels(made.id);
    await communities.updateChannel(made.id, general!.id, { categoryId: null });
    let [group] = await communities.getGroups(made.id);
    expect(group!.categories.find((c) => c.id.endsWith('#uncategorized'))).toMatchObject({ name: 'Channels', channelIds: [general!.id] });
    const category = group!.categories.find((c) => c.channelIds.includes(media!.id))!;
    await communities.deleteCategory(made.id, category.id);
    [group] = await communities.getGroups(made.id);
    expect(group!.categories.find((c) => c.id === category.id)).toBeUndefined();
    expect(group!.categories.find((c) => c.id.endsWith('#uncategorized'))?.channelIds).toEqual(expect.arrayContaining([general!.id, media!.id]));
    expect((await communities.getChannels(made.id)).find((c) => c.id === media!.id)?.categoryId).toBeNull();
  });

  it('clamps a channel position into its category', async () => {
    const { communities } = createMockServices();
    await communities.updateChannel('vgc', 'logistics', { position: -1 });
    const org = () => communities.getGroups('vgc').then((gs) => gs.flatMap((g) => g.categories).find((c) => c.channelIds.includes('logistics'))!.channelIds);
    expect((await org())[0]).toBe('logistics');
    await communities.updateChannel('vgc', 'logistics', { position: 999 });
    expect((await org()).at(-1)).toBe('logistics');
  });

  it('refuses to delete a group that still has roles, like the server', async () => {
    const { communities } = createMockServices();
    await expect(communities.deleteGroup('vgc', 'vgc-sc')).rejects.toMatchObject({ status: 409 });
  });
});
