import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@/services/http/client';
import { useUi } from '@/stores/uiStore';
import { qk } from '@/hooks/queries';

const A = 'https://a.example';
const k1 = `${A}|k1`;
const user = (id: string, name: string) => ({ id: `${A}|${id}`, handle: id, instanceHost: 'a.example', displayName: name, presence: 'offline' as const, activity: null });
const communities = {
  listMyCommunities: vi.fn(async () => [{ id: k1, instanceId: A, name: 'Hangar', myRole: 'Member' }]),
  listMembers: vi.fn(async () => [user('u1', 'Alice'), user('u2', 'Bob')]),
  openDirect: vi.fn(),
};
const identity = { me: vi.fn(async () => user('u1', 'Alice')) };
vi.mock('@/services/container', () => ({ services: () => ({ communities, identity }) }));
const openConversation = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openConversation: (id: string) => openConversation(id), openChannel: vi.fn(), openModule: vi.fn() }));

const { MembersPanel } = await import('./MembersPanel');

let client: QueryClient;
function show() {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><Tooltip.Provider><MembersPanel /></Tooltip.Provider></QueryClientProvider>);
}

describe('members panel', () => {
  beforeEach(() => { vi.clearAllMocks(); useUi.setState({ activeCommunityId: k1 }); });

  it("lists the active community's members with a Message button, not for me", async () => {
    show();
    expect(await screen.findByText('Bob')).toBeTruthy();
    expect(screen.getByText('Alice')).toBeTruthy();
    await waitFor(() => expect(screen.getByRole('button', { name: 'Message Bob' })).toBeTruthy());
    expect(screen.queryByRole('button', { name: 'Message Alice' })).toBeNull();
  });

  it("drops a refusal when the panel moves to another community", async () => {
    communities.openDirect.mockRejectedValue(new ApiError('no_shared_community', 'No.', 403));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Message Bob' }));
    expect(await screen.findByRole('alert')).toBeTruthy();
    act(() => useUi.setState({ activeCommunityId: `${A}|k2` }));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('Message opens the conversation and selects it in Direct messages', async () => {
    communities.openDirect.mockResolvedValue({ id: `${A}|d1` });
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Message Bob' }));
    await waitFor(() => expect(communities.openDirect).toHaveBeenCalledWith(A, `${A}|u2`));
    await waitFor(() => expect(openConversation).toHaveBeenCalledWith(`${A}|d1`));
  });

  it('refreshes the conversation list so a new conversation shows at once', async () => {
    communities.openDirect.mockResolvedValue({ id: `${A}|d1` });
    show();
    const spy = vi.spyOn(client, 'invalidateQueries');
    fireEvent.click(await screen.findByRole('button', { name: 'Message Bob' }));
    await waitFor(() => expect(spy.mock.calls.map(([f]) => JSON.stringify(f?.queryKey))).toContain(JSON.stringify(qk.dms)));
  });

  it("says why a conversation can't start", async () => {
    communities.openDirect.mockRejectedValue(new ApiError('direct_messages_closed', 'closed', 403));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Message Bob' }));
    expect(await screen.findByText("Bob isn't accepting new conversations.")).toBeTruthy();
  });
});
