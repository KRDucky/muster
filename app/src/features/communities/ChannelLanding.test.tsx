import { act, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
let state = 'signed-out';
const getChannel = vi.fn();
const openChannel = vi.fn();
vi.mock('@/services/container', () => ({
  services: () => ({
    communities: { getChannel },
    servers: { list: async () => [{ id: A, host: 'a.example', name: 'A' }], state: () => state, subscribe: () => () => undefined },
  }),
}));
vi.mock('@/features/workspaces/actions', () => ({ openChannel: (...a: unknown[]) => openChannel(...a) }));
const openForumPost = vi.fn();
vi.mock('@/features/forums/openPost', () => ({ openForumPost: (...a: unknown[]) => openForumPost(...a) }));
const { ChannelLanding } = await import('./ChannelLanding');

function land(path = '/channel/c1') {
  window.history.replaceState(null, '', path);
  render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><ChannelLanding /></QueryClientProvider>);
}

describe('channel link page', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    state = 'signed-out';
    useServerConnections.setState({ states: {}, signInFor: null, signInInvite: null });
    useUi.setState({ activeCommunityId: '' });
  });

  it('opens the channel in its community when signed in', async () => {
    state = 'authenticated';
    getChannel.mockResolvedValue({ id: `${A}|c1`, communityId: `${A}|k1`, name: 'general' });
    land();
    await waitFor(() => expect(openChannel).toHaveBeenCalledWith(`${A}|c1`));
    expect(useUi.getState().activeCommunityId).toBe(`${A}|k1`);
    expect(window.location.pathname).toBe('/');
  });

  it('asks a signed-out visitor to sign in, then opens the channel', async () => {
    getChannel.mockResolvedValue({ id: `${A}|c1`, communityId: `${A}|k1`, name: 'general' });
    land();
    await waitFor(() => expect(useServerConnections.getState().signInFor).toBe(A));
    expect(getChannel).not.toHaveBeenCalled();
    act(() => { useServerConnections.setState({ states: { [A]: 'authenticated' } }); });
    await waitFor(() => expect(openChannel).toHaveBeenCalledWith(`${A}|c1`));
  });

  it("says so when the channel can't be opened", async () => {
    state = 'authenticated';
    getChannel.mockRejectedValue(new Error('Channel not found'));
    land();
    expect(await screen.findByText("This channel link can't be opened: Channel not found")).toBeInTheDocument();
  });

  it('opens a forum post link at that post, in its community', async () => {
    state = 'authenticated';
    getChannel.mockResolvedValue({ id: `${A}|f1`, communityId: `${A}|k1`, name: 'guides', type: 'forum' });
    land('/channel/f1/post/p45');
    await waitFor(() => expect(openForumPost).toHaveBeenCalledWith(`${A}|p45`, `${A}|f1`));
    expect(useUi.getState().activeCommunityId).toBe(`${A}|k1`);
    expect(openChannel).not.toHaveBeenCalled();
    expect(window.location.pathname).toBe('/');
  });
});
