import { act, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const CODE = '0123456789abcdef0123456789abcdef';
let state = 'signed-out';
const communities = { previewInvite: vi.fn(), joinByInvite: vi.fn() };
vi.mock('@/services/container', () => ({
  services: () => ({
    communities,
    servers: { list: async () => [{ id: A, host: 'a.example', name: 'A' }], state: () => state, subscribe: () => () => undefined },
  }),
}));

const { InviteLanding } = await import('./InviteLanding');

function land() {
  window.history.replaceState(null, '', `/invite/${CODE}`);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><InviteLanding /></QueryClientProvider>);
}

const preview = (usable: boolean) => ({ communityName: 'Weekend Wing', communityTag: 'WW', serverName: 'Muster', registration: 'application', usable });

describe('invite page', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    state = 'signed-out';
    useServerConnections.setState({ states: {}, signInFor: null, signInInvite: null });
    useUi.setState({ activeCommunityId: '' });
  });

  it("the invite page says a used-up invite can't be used", async () => {
    communities.previewInvite.mockResolvedValue(preview(false));
    land();
    expect(await screen.findByText("This invite to Weekend Wing can't be used any more.")).toBeInTheDocument();
    expect(useServerConnections.getState().signInFor).toBeNull();
    expect(window.location.pathname).toBe('/');
  });

  it('opens sign-up for the community when signed out', async () => {
    communities.previewInvite.mockResolvedValue(preview(true));
    land();
    await waitFor(() => expect(useServerConnections.getState().signInFor).toBe(A));
    expect(useServerConnections.getState().signInInvite).toEqual({ code: CODE, communityName: 'Weekend Wing' });
    expect(communities.previewInvite).toHaveBeenCalledWith(A, CODE);
  });

  it('joins at once when already signed in', async () => {
    state = 'authenticated';
    communities.previewInvite.mockResolvedValue(preview(true));
    communities.joinByInvite.mockResolvedValue({ id: `${A}|k1`, instanceId: A });
    land();
    await waitFor(() => expect(useUi.getState().activeCommunityId).toBe(`${A}|k1`));
    expect(communities.joinByInvite).toHaveBeenCalledWith(CODE, A);
  });

  it('waits for a signed-in server to finish connecting, then joins instead of offering sign-up', async () => {
    state = 'connecting';
    communities.previewInvite.mockResolvedValue(preview(true));
    communities.joinByInvite.mockResolvedValue({ id: `${A}|k1`, instanceId: A });
    land();
    await waitFor(() => expect(communities.previewInvite).toHaveBeenCalled());
    await act(async () => { await new Promise((r) => setTimeout(r, 20)); });
    expect(useServerConnections.getState().signInFor).toBeNull();
    act(() => { state = 'authenticated'; useServerConnections.setState({ states: { [A]: 'authenticated' } }); });
    await waitFor(() => expect(useUi.getState().activeCommunityId).toBe(`${A}|k1`));
    expect(useServerConnections.getState().signInFor).toBeNull();
  });

  it('says an unknown invite is unknown', async () => {
    communities.previewInvite.mockRejectedValue(Object.assign(new Error('This invite is unknown, used up, expired or revoked.'), { code: 'invite_invalid' }));
    land();
    expect(await screen.findByText('This invite is unknown, used up, expired or revoked.')).toBeInTheDocument();
  });
});
