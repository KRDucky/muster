import { act, fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const A = 'https://a.example';
const openModule = vi.fn();
const failing = { on: false };
const caps = { singleCommunity: false, hasCommunity: false };
vi.mock('@/features/workspaces/actions', () => ({ openModule: (...a: unknown[]) => openModule(...a) }));
vi.mock('@/services/container', () => ({
  services: () => ({
    communities: {
      listMyCommunities: async () => { if (failing.on) throw new Error('down'); return [
        { id: `${A}|k1`, name: 'Weekend Wing', instanceId: A, memberCount: 2, onlineCount: null },
        { id: `${A}|k2`, name: 'Test Wing', instanceId: A, memberCount: 1, onlineCount: null },
      ]; },
      listInstances: async () => [],
    },
    servers: { list: async () => [{ id: A, host: 'a.example', name: 'A' }], state: () => 'authenticated', subscribe: () => () => undefined, capabilities: async () => ({ registration: 'closed', ...caps }) },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));

const { CommunityRail } = await import('./CommunityRail');
const { useShell } = await import('@/stores/shellStore');
const { useUi } = await import('@/stores/uiStore');

const wrap = (ui: ReactNode) => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><Tooltip.Provider>{ui}</Tooltip.Provider></QueryClientProvider>);
};
const media = { on: false, listeners: new Set<() => void>() };
const narrow = (on: boolean) => { media.on = on; vi.stubGlobal('matchMedia', (q: string) => ({ get matches() { return media.on; }, media: q, addEventListener: (_: string, l: () => void) => media.listeners.add(l), removeEventListener: (_: string, l: () => void) => media.listeners.delete(l) })); };
const flip = (on: boolean) => act(() => { media.on = on; media.listeners.forEach((l) => l()); });

describe('community rail', () => {
  beforeEach(() => { caps.singleCommunity = false; caps.hasCommunity = false; narrow(false); useShell.setState({ view: 'home', lastPreset: 'events' }); useUi.setState({ activeCommunityId: `${A}|k1` }); });
  afterEach(() => vi.unstubAllGlobals());

  it('lists every community and switches to it, leaving Home', async () => {
    wrap(<CommunityRail />);
    const test = await screen.findByRole('button', { name: 'Test Wing' });
    expect(screen.getByRole('button', { name: 'Weekend Wing' }).getAttribute('aria-current')).toBeNull(); // on Home, no community is current
    fireEvent.click(test);
    expect(useUi.getState().activeCommunityId).toBe(`${A}|k2`);
    expect(useShell.getState().view).toBe('events');
    expect(test.getAttribute('aria-current')).toBe('true');
    expect(test.hasAttribute('aria-pressed')).toBe(false);
  });

  it('Home shows the Home view', async () => {
    useShell.setState({ view: 'community' });
    wrap(<CommunityRail />);
    const home = screen.getByRole('button', { name: 'Home' });
    expect(home.getAttribute('aria-current')).toBeNull();
    fireEvent.click(home);
    expect(useShell.getState().view).toBe('home');
    expect(home.getAttribute('aria-current')).toBe('true');
  });

  it('the add button offers create, join and discover', async () => {
    wrap(<CommunityRail />);
    fireEvent.click(screen.getByRole('button', { name: 'Add a community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Discover servers' }));
    expect(openModule).toHaveBeenCalledWith('discover');
    fireEvent.click(screen.getByRole('button', { name: 'Add a community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Create community' }));
    expect(await screen.findByRole('dialog', { name: 'Create a community' })).toBeInTheDocument();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    fireEvent.click(screen.getByRole('button', { name: 'Add a community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Join with invite' }));
    expect(await screen.findByRole('dialog', { name: 'Join with an invite' })).toBeInTheDocument();
  });

  it('says so when communities cannot be loaded, with a retry', async () => {
    failing.on = true;
    try {
      wrap(<CommunityRail />);
      expect(await screen.findByRole('button', { name: "Couldn't load communities. Retry" })).toBeTruthy();
    } finally { failing.on = false; }
  });

  it('an open create dialog keeps what was typed when the window crosses the narrow breakpoint', async () => {
    wrap(<CommunityRail />);
    fireEvent.click(screen.getByRole('button', { name: 'Add a community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Create community' }));
    const dialog = await screen.findByRole('dialog', { name: 'Create a community' });
    const input = dialog.querySelector('input')!;
    fireEvent.change(input, { target: { value: 'Night Owls' } });
    flip(true);
    expect((screen.getByRole('dialog', { name: 'Create a community' }).querySelector('input') as HTMLInputElement).value).toBe('Night Owls');
  });

  it('collapses into one Communities button on narrow screens', async () => {
    narrow(true);
    wrap(<CommunityRail />);
    expect(screen.queryByRole('button', { name: 'Test Wing' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Communities' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Test Wing' }));
    expect(useUi.getState().activeCommunityId).toBe(`${A}|k2`);
  });

  it('hides Create community on a server that has its community', async () => {
    caps.singleCommunity = true;
    caps.hasCommunity = true;
    wrap(<CommunityRail />);
    await screen.findByRole('button', { name: 'Test Wing' });
    fireEvent.click(screen.getByRole('button', { name: 'Add a community' }));
    expect(await screen.findByRole('button', { name: 'Join with invite' })).toBeInTheDocument();
    await act(async () => { await new Promise((r) => setTimeout(r, 0)); });
    expect(screen.queryByRole('button', { name: 'Create community' })).toBeNull();
  });
});
