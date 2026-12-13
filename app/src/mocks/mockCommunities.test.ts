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

  it('lays out a starter kind and lists the kinds like the server', async () => {
    const { communities } = createMockServices();
    const [server] = await communities.listInstances();
    const kinds = await communities.listKinds(server!.id);
    expect(kinds.map((k) => k.id)).toEqual(['milsim', 'clan', 'friends', 'creator', 'blank']);
    const made = await communities.createCommunity(server!.id, { name: 'Pals', tag: 'pl', description: '', kind: 'friends' });
    const channels = await communities.getChannels(made.id);
    expect(channels.map((c) => [c.type, c.name])).toEqual([['text', 'general'], ['media', 'media'], ['voice', 'hangout']]);
  });
});
