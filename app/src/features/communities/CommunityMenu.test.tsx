import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { describe, expect, it, vi } from 'vitest';
import type { Community } from '@/types/models';

const openModule = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openModule: (...a: unknown[]) => openModule(...a) }));
const leaveCommunity = vi.fn(async () => undefined);
let admin = false;
vi.mock('@/services/container', () => ({
  services: () => ({
    communities: { listInvites: async () => [], leaveCommunity },
    accounts: { account: async () => ({ isInstanceAdmin: admin }) },
    servers: { capabilities: async () => ({ features: admin ? ['admin.web'] : [], modules: {} }), state: () => 'authenticated' },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { CommunityMenu } = await import('./CommunityMenu');

const wing = (myRole: Community['myRole']) => ({ id: 'https://a.example|k1', name: 'Weekend Wing', instanceId: 'https://a.example', myRole } as Community);
const open = async (role: Community['myRole']) => {
  render(<QueryClientProvider client={new QueryClient()}><CommunityMenu community={wing(role)} /></QueryClientProvider>);
  fireEvent.pointerDown(screen.getByRole('button', { name: 'Weekend Wing, community menu' }), { button: 0, ctrlKey: false });
  return screen.findByRole('menuitem', { name: 'Invite people' });
};

describe('community menu', () => {
  it('members can leave, after confirming', async () => {
    await open('Member');
    fireEvent.click(screen.getByRole('menuitem', { name: 'Leave community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Leave' }));
    await waitFor(() => expect(leaveCommunity).toHaveBeenCalledWith('https://a.example|k1'));
  });

  it("the owner can't leave without handing the community over first", async () => {
    await open('Owner');
    expect(screen.queryByRole('menuitem', { name: 'Leave community' })).toBeNull();
  });

  it("instance administrators reach the server's admin dashboard", async () => {
    admin = true;
    await open('Member');
    const link = await screen.findByRole('menuitem', { name: 'Server admin dashboard' });
    expect(link.getAttribute('href')).toBe('https://a.example/admin');
    admin = false;
  });

  it('owners reach community settings from the community menu', async () => {
    await open('Owner');
    fireEvent.click(screen.getByRole('menuitem', { name: 'Community settings' }));
    expect(openModule).toHaveBeenCalledWith('administration');
  });

  it('members get invite and capabilities but not settings', async () => {
    await open('Member');
    expect(screen.queryByRole('menuitem', { name: 'Community settings' })).toBeNull();
    fireEvent.click(screen.getByRole('menuitem', { name: 'Server capabilities' }));
    expect(openModule).toHaveBeenCalledWith('capabilities');
  });
});
