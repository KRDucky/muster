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
});
