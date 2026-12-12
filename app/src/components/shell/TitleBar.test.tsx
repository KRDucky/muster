import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import type { ReactNode } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const A = 'https://a.example';
const state = { admin: true, features: ['admin.web'] as string[] };
vi.mock('@/services/container', () => ({
  services: () => ({
    communities: { listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Weekend Wing', instanceId: A, memberCount: 2, onlineCount: null }], listInstances: async () => [] },
    servers: { list: async () => [{ id: A, host: 'a.example', name: 'A' }], state: () => 'authenticated', subscribe: () => () => undefined, capabilities: async () => ({ features: state.features }) },
    accounts: { account: async () => ({ serverId: A, userId: 'u', username: 'alice', displayName: 'Alice', email: null, twoFactor: false, isInstanceAdmin: state.admin }) },
    identity: { me: async () => ({ id: 'u', displayName: 'Alice', presence: 'online' }) },
    notifications: { list: async () => [] },
  }),
  desktop: () => ({ isNative: false, storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));

const { CommunitySwitcher, TitleBar } = await import('./TitleBar');
const { PresetTabs } = await import('./PresetTabs');
const { AccountMenu } = await import('./AccountMenu');
const { useShell } = await import('@/stores/shellStore');

const wrap = (ui: ReactNode) => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><Tooltip.Provider>{ui}</Tooltip.Provider></QueryClientProvider>);
};

describe('preset tabs', () => {
  beforeEach(() => useShell.setState({ view: 'community', lastPreset: 'community' }));

  it('shows the four preset tabs as a tablist, Community selected', () => {
    wrap(<PresetTabs />);
    const list = screen.getByRole('tablist', { name: 'Layout' });
    expect(within(list).getAllByRole('tab').map((t) => t.textContent)).toEqual(['Community', 'Operations', 'Events', 'Streaming']);
    expect(screen.getByRole('tab', { name: 'Community', selected: true })).toBeTruthy();
  });

  it('arrow keys move between tabs and Enter switches preset', async () => {
    wrap(<PresetTabs />);
    screen.getByRole('tab', { name: 'Community' }).focus();
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' });
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('tab', { name: 'Operations' })));
    expect(useShell.getState().view).toBe('community'); // arrowing past a tab does not switch
    fireEvent.keyDown(document.activeElement!, { key: 'Enter' });
    expect(useShell.getState().view).toBe('operations');
  });

  it('hides the tabs on Home', () => {
    useShell.setState({ view: 'home' });
    wrap(<PresetTabs />);
    expect(screen.queryByRole('tablist')).toBeNull();
  });
});

describe('account menu', () => {
  it('offers the server admin dashboard to instance administrators only', async () => {
    state.admin = true; state.features = ['admin.web'];
    const first = wrap(<AccountMenu serverId={A} />);
    fireEvent.pointerDown(await screen.findByRole('button', { name: 'Account menu' }), { button: 0, ctrlKey: false });
    const item = await screen.findByRole('menuitem', { name: 'Server admin dashboard' });
    expect(item.closest('a')?.getAttribute('href')).toBe(`${A}/admin`);
    first.unmount();

    state.admin = false;
    wrap(<AccountMenu serverId={A} />);
    fireEvent.pointerDown(await screen.findByRole('button', { name: 'Account menu' }), { button: 0, ctrlKey: false });
    expect(await screen.findByRole('menuitem', { name: 'Preferences' })).toBeTruthy();
    expect(screen.queryByRole('menuitem', { name: 'Server admin dashboard' })).toBeNull();
  });
});

describe('title bar', () => {
  it('has no Customize button', async () => {
    useShell.setState({ view: 'community' });
    wrap(<TitleBar />);
    expect(await screen.findByRole('tablist', { name: 'Layout' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /customiz/i })).toBeNull();
  });
});

describe('community switcher', () => {
  it('offers creating a community and joining one with an invite', async () => {
    wrap(<CommunitySwitcher />);
    fireEvent.click(screen.getByRole('button', { name: 'Switch community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Create community' }));
    expect(await screen.findByRole('dialog', { name: 'Create a community' })).toBeInTheDocument();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    fireEvent.click(screen.getByRole('button', { name: 'Switch community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Join with invite' }));
    expect(await screen.findByRole('dialog', { name: 'Join with an invite' })).toBeInTheDocument();
  });
});
