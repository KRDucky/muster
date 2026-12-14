import { describe, expect, it } from 'vitest';
import { ApiError } from '@/services/http/client';
import { createMockServices } from './mockServices';

// As server/src/communities/roles.rs: names are trimmed, 1 to 40 characters on one line.
describe('mock roles, like the server', () => {
  const refusal = async (p: Promise<unknown>) => { try { await p; } catch (e) { return e; } return null; };

  it('refuses a blank, too long or multi-line name when creating', async () => {
    const admin = createMockServices().administration;
    for (const name of ['   ', 'x'.repeat(41), 'two\nlines']) {
      const e = await refusal(admin.createRole('vgc', { name, color: '', permissions: [] }));
      expect(e, JSON.stringify(name)).toBeInstanceOf(ApiError);
      expect((e as ApiError).fields?.name).toBeTruthy();
    }
  });

  it('refuses a too long or multi-line name when editing', async () => {
    const admin = createMockServices().administration;
    for (const name of ['x'.repeat(41), 'two\nlines']) {
      const e = await refusal(admin.updateRole('vgc', 'officer', { name, color: '', permissions: [], position: 2 }));
      expect((e as ApiError).fields?.name, JSON.stringify(name)).toBeTruthy();
    }
  });

  it("keeps its own copy of a new role's permissions", async () => {
    const admin = createMockServices().administration;
    const permissions = ['messages.send'];
    const role = await admin.createRole('vgc', { name: 'Scout', color: '', permissions });
    permissions.push('members.ban');
    expect((await admin.listRoles('vgc')).find((r) => r.id === role.id)?.permissions).toEqual(['messages.send']);
  });
});
