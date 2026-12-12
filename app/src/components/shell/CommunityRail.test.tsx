import { fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const A = 'https://a.example';
const openModule = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openModule: (...a: unknown[]) => openModule(...a) }));
vi.mock('@/services/container', () => ({
  services: () => ({
    communities: {
      listMyCommunities: async () => [
        { id: `${A}|k1`, name: 'Weekend Wing', instanceId: A, memberCount: 2, onlineCount: null },
        { id: `${A}|k2`, name: 'Test Wing', instanceId: A, memberCount: 1, onlineCount: null },
      ],
      listInstances: async () => [],
    },
    servers: { list: async () => [{ id: A, host: 'a.example', name: 'A' }], state: () => 'authenticated', subscribe: () => () => undefined },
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
const narrow = (on: boolean) => vi.stubGlobal('matchMedia', (q: string) => ({ matches: on, media: q, addEventListener: () => undefined, removeEventListener: () => undefined }));

describe('community rail', () => {
  beforeEach(() => { narrow(false); useShell.setState({ view: 'home', lastPreset: 'events' }); useUi.setState({ activeCommunityId: `${A}|k1` }); });
  afterEach(() => vi.unstubAllGlobals());

  it('lists every community and switches to it, leaving Home', async () => {
    wrap(<CommunityRail />);
    const test = await screen.findByRole('button', { name: 'Test Wing' });
    expect(screen.getByRole('button', { name: 'Weekend Wing' }).getAttribute('aria-pressed')).toBe('false'); // on Home, no community is pressed
    fireEvent.click(test);
    expect(useUi.getState().activeCommunityId).toBe(`${A}|k2`);
    expect(useShell.getState().view).toBe('events');
    expect(test.getAttribute('aria-pressed')).toBe('true');
  });

  it('Home shows the Home view', async () => {
    useShell.setState({ view: 'community' });
    wrap(<CommunityRail />);
    const home = screen.getByRole('button', { name: 'Home' });
    expect(home.getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(home);
    expect(useShell.getState().view).toBe('home');
    expect(home.getAttribute('aria-pressed')).toBe('true');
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

  it('collapses into one Communities button on narrow screens', async () => {
    narrow(true);
    wrap(<CommunityRail />);
    expect(screen.queryByRole('button', { name: 'Test Wing' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Communities' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Test Wing' }));
    expect(useUi.getState().activeCommunityId).toBe(`${A}|k2`);
  });
});
