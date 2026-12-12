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

  const wireApplication = { id: 'a1', communityId: 'k1', userId: 'u9', username: 'kestrel', displayName: 'Kestrel', questions: ['Main game?', 'Timezone?'], answers: ['Arma 3', 'UTC'], status: 'pending', createdAt: '2026-12-12T10:00:00Z', decidedAt: null };

  it("lists a community's pending applications", async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /communities/k1/applications': { items: [wireApplication], nextCursor: null } } });
    const list = await createAdministration(api, { updateChannel: vi.fn() }).listApplications(k1);
    expect(calls[0]?.settings.query?.get('status')).toBe('pending');
    expect(list).toEqual([{
      id: tag(A, 'k1:a1'), communityId: k1, applicantName: 'Kestrel', game: '', timezone: '', submittedAt: '2026-12-12T10:00:00Z', status: 'pending',
      answers: [{ question: 'Main game?', answer: 'Arma 3' }, { question: 'Timezone?', answer: 'UTC' }],
    }]);
  });

  it("approves through the community's applications route", async () => {
    const { api, calls } = fakeApi({ [A]: {
      'GET /communities/k1/applications': { items: [wireApplication], nextCursor: null },
      'POST /communities/k1/applications/a1/approve': null,
      'POST /communities/k1/applications/a1/deny': null,
    } });
    const admin = createAdministration(api, { updateChannel: vi.fn() });
    const [listed] = await admin.listApplications(k1);
    await expect(admin.decideApplication(listed!.id, 'approved')).resolves.toMatchObject({ applicantName: 'Kestrel', status: 'approved' });
    expect(calls.at(-1)).toMatchObject({ origin: A, method: 'POST', path: '/communities/k1/applications/a1/approve' });
    await admin.decideApplication(listed!.id, 'denied');
    expect(calls.at(-1)).toMatchObject({ path: '/communities/k1/applications/a1/deny' });
  });
});
