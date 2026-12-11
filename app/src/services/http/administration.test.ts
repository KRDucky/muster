import { describe, expect, it, vi } from 'vitest';
import { createAdministration } from './administration';
import { fakeApi } from './fakeApi.testutil';
import { tag } from './scopedId';

const A = 'https://a.example';
const k1 = tag(A, 'k1');

describe('administration (live part)', () => {
  it("imports a template into the community's server", async () => {
    const { api, calls } = fakeApi({ [A]: { 'POST /communities/k1/import/discord': { categories: 2, channels: 9, roles: 3 } } });
    const admin = createAdministration(api, { updateChannel: vi.fn() });
    await expect(admin.importDiscordTemplate(k1, 'https://discord.new/abc')).resolves.toEqual({ categories: 2, channels: 9, roles: 3 });
    expect(calls[0]).toMatchObject({ origin: A, method: 'POST', path: '/communities/k1/import/discord', body: { url: 'https://discord.new/abc' } });
  });

  it('answers invalid_response for a malformed result', async () => {
    const { api } = fakeApi({ [A]: { 'POST /communities/k1/import/discord': { categories: 'two' } } });
    const admin = createAdministration(api, { updateChannel: vi.fn() });
    await expect(admin.importDiscordTemplate(k1, 'https://discord.new/abc')).rejects.toMatchObject({ code: 'invalid_response' });
  });

  it('archives through updateChannel', async () => {
    const { api } = fakeApi({ [A]: {} });
    const updateChannel = vi.fn(async () => ({}) as never);
    await createAdministration(api, { updateChannel }).archiveChannel(k1, tag(A, 'c1'), true);
    expect(updateChannel).toHaveBeenCalledWith(k1, tag(A, 'c1'), { archived: true });
  });
});
