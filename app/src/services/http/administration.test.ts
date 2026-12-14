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
    await admin.decideApplication(listed!.id, 'approved');
    expect(calls.at(-1)).toMatchObject({ origin: A, method: 'POST', path: '/communities/k1/applications/a1/approve' });
    await admin.decideApplication(listed!.id, 'denied');
    expect(calls.at(-1)).toMatchObject({ path: '/communities/k1/applications/a1/deny' });
  });

  it("lists a community's roles with server-tagged ids", async () => {
    const { api } = fakeApi({ [A]: { 'GET /communities/k1/roles': { items: [
      { id: 'r2', groupId: 'g1', name: 'Pilot', color: '#3366ff', position: 1, permissions: ['voice.whisper'], isDefault: false, memberCount: 4 },
      { id: 'r1', groupId: null, name: 'Everyone', color: null, position: 0, permissions: ['channels.view'], isDefault: true, memberCount: 9 },
    ], nextCursor: null } } });
    const roles = await createAdministration(api, { updateChannel: vi.fn() }).listRoles(k1);
    expect(roles).toEqual([
      { id: tag(A, 'r2'), communityId: k1, groupId: tag(A, 'g1'), name: 'Pilot', color: '#3366ff', position: 1, permissions: ['voice.whisper'], memberCount: 4, isDefault: false },
      { id: tag(A, 'r1'), communityId: k1, groupId: null, name: 'Everyone', color: 'var(--mu-text-2)', position: 0, permissions: ['channels.view'], memberCount: 9, isDefault: true },
    ]);
  });

  it("deletes a role through the community's roles route", async () => {
    const { api, calls } = fakeApi({ [A]: { 'DELETE /communities/k1/roles/r2': null } });
    await createAdministration(api, { updateChannel: vi.fn() }).deleteRole(k1, tag(A, 'r2'));
    expect(calls[0]).toMatchObject({ origin: A, method: 'DELETE', path: '/communities/k1/roles/r2' });
  });

  describe('role editing', () => {
    const wire = { id: 'r2', groupId: null, name: 'Pilot', color: '#3366ff', position: 2, permissions: ['voice.whisper'], isDefault: false, memberCount: 0 };

    it("reads the server's permission catalogue", async () => {
      const { api, calls } = fakeApi({ [A]: { 'GET /permissions': [{ name: 'voice.whisper', description: 'Whisper', channelScoped: true }] } });
      await expect(createAdministration(api, { updateChannel: vi.fn() }).listPermissions(k1)).resolves.toEqual([{ name: 'voice.whisper', description: 'Whisper', channelScoped: true }]);
      expect(calls[0]).toMatchObject({ origin: A, path: '/permissions' });
    });

    it('creates a role, in a group when one is given', async () => {
      const { api, calls } = fakeApi({ [A]: { 'POST /communities/k1/roles': { ...wire, groupId: 'g1' } } });
      const role = await createAdministration(api, { updateChannel: vi.fn() }).createRole(k1, { name: 'Pilot', color: '#3366ff', permissions: ['voice.whisper'], groupId: tag(A, 'g1') });
      expect(calls[0]).toMatchObject({ method: 'POST', path: '/communities/k1/roles', body: { name: 'Pilot', color: '#3366ff', permissions: ['voice.whisper'], groupId: 'g1' } });
      expect(role).toMatchObject({ id: tag(A, 'r2'), groupId: tag(A, 'g1') });
    });

    it('updates name, colour, permissions and position in one PUT, sending no colour for an unset one', async () => {
      const { api, calls } = fakeApi({ [A]: { 'PUT /communities/k1/roles/r2': wire } });
      await createAdministration(api, { updateChannel: vi.fn() }).updateRole(k1, tag(A, 'r2'), { name: 'Pilot', color: 'var(--mu-text-2)', permissions: ['voice.whisper'], position: 3 });
      expect(calls[0]).toMatchObject({ method: 'PUT', path: '/communities/k1/roles/r2', body: { name: 'Pilot', color: null, permissions: ['voice.whisper'], position: 3 } });
    });

    it('clones a role on the server', async () => {
      const { api, calls } = fakeApi({ [A]: { 'POST /communities/k1/roles/r2/clone': { ...wire, id: 'r3', name: 'Pilot copy' } } });
      const copy = await createAdministration(api, { updateChannel: vi.fn() }).cloneRole(k1, tag(A, 'r2'));
      expect(calls[0]).toMatchObject({ method: 'POST', path: '/communities/k1/roles/r2/clone', body: {} });
      expect(copy.id).toBe(tag(A, 'r3'));
    });
  });
});
