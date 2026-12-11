import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@/services/http/client';
import { useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const C = 'https://c.example';
const remember = vi.fn(async (input: string) => ({ id: input, host: new URL(input).host }));
const communities = {
  createCommunity: vi.fn(),
  createChannel: vi.fn(),
  joinByInvite: vi.fn(),
  createInvite: vi.fn(),
};
const servers = [
  { id: A, host: 'a.example', name: 'A' },
  { id: C, host: 'c.example', name: 'C' },
];
vi.mock('@/services/container', () => ({
  services: () => ({
    communities,
    servers: { list: async () => servers, remember, state: (id: string) => (id === A ? 'authenticated' : 'signed-out'), subscribe: () => () => undefined },
  }),
}));

const { CreateCommunityDialog, JoinCommunityDialog } = await import('./CommunityDialogs');

function show(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
}

describe('community dialogs', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useServerConnections.setState({ states: { [A]: 'authenticated', [C]: 'signed-out' }, signInFor: null });
  });

  it('says to sign in to the invite\'s server first, and sends the code nowhere', async () => {
    communities.joinByInvite.mockRejectedValue(new ApiError('not_signed_in', 'Sign in to c.example first, then open the invite again.'));
    show(<JoinCommunityDialog open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText('Invite link or code'), { target: { value: `${C}/invite/AbC123` } });
    fireEvent.click(screen.getByRole('button', { name: 'Join' }));
    expect(await screen.findByText('Sign in to c.example first, then open the invite again.')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Sign in to c.example' }));
    expect(useServerConnections.getState().signInFor).toBe(C);
  });

  it('shows the server\'s reason under the field it is about', async () => {
    communities.createCommunity.mockRejectedValue(new ApiError('validation_failed', 'Check the fields.', 400, { tag: 'Use 1–4 letters or digits.' }));
    show(<CreateCommunityDialog open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Heresy' } });
    fireEvent.change(screen.getByLabelText('Tag'), { target: { value: 'TOOLONG' } });
    // The server to create on is known once the server list has loaded.
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(await screen.findByText('Use 1–4 letters or digits.')).toBeInTheDocument();
    expect(screen.getByLabelText('Tag')).toHaveAttribute('aria-invalid', 'true');
    expect(communities.createCommunity).toHaveBeenCalledWith(A, { name: 'Heresy', tag: 'TOOLONG', description: '' });
  });

  it('offers to add a server it does not know before signing in there', async () => {
    const D = 'https://d.example';
    communities.joinByInvite.mockRejectedValue(new ApiError('not_signed_in', 'Sign in to d.example first, then open the invite again.'));
    show(<JoinCommunityDialog open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText('Invite link or code'), { target: { value: `${D}/invite/AbC123` } });
    fireEvent.click(screen.getByRole('button', { name: 'Join' }));
    await screen.findByText('Sign in to d.example first, then open the invite again.');
    expect(screen.queryByRole('button', { name: 'Sign in to d.example' })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Add d.example and sign in' }));
    await waitFor(() => expect(useServerConnections.getState().signInFor).toBe(D));
    expect(remember).toHaveBeenCalledWith(D);
  });

  const fillCreate = () => {
    show(<CreateCommunityDialog open onOpenChange={() => undefined} />);
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Hangar' } });
    fireEvent.change(screen.getByLabelText('Tag'), { target: { value: 'HG' } });
  };
  const made = { id: `${A}|k9`, instanceId: A, name: 'Hangar' };

  it('creates #general after the community when the box is ticked', async () => {
    communities.createCommunity.mockResolvedValue(made);
    communities.createChannel.mockResolvedValue({ id: `${A}|c1` });
    fillCreate();
    expect((screen.getByLabelText('Start with a #general channel') as HTMLInputElement).checked).toBe(true);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(communities.createChannel).toHaveBeenCalledWith(`${A}|k9`, { name: 'general', type: 'text', groupId: null, categoryId: null }));
  });

  it('skips #general when the box is unticked', async () => {
    communities.createCommunity.mockResolvedValue(made);
    fillCreate();
    fireEvent.click(screen.getByLabelText('Start with a #general channel'));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(communities.createCommunity).toHaveBeenCalled());
    expect(communities.createChannel).not.toHaveBeenCalled();
  });

  it('still opens the community and says so if #general could not be made', async () => {
    communities.createCommunity.mockResolvedValue(made);
    communities.createChannel.mockRejectedValue(new ApiError('conflict', 'A community can have at most 500 channels', 409));
    const onOpenChange = vi.fn();
    show(<CreateCommunityDialog open onOpenChange={onOpenChange} />);
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Hangar' } });
    fireEvent.change(screen.getByLabelText('Tag'), { target: { value: 'HG' } });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(await screen.findByText('The community was created, but #general could not be: A community can have at most 500 channels')).toBeTruthy();
    expect(useUi.getState().activeCommunityId).toBe(`${A}|k9`);
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
    // Creating again would make a second community: only Close is offered now.
    expect(screen.queryByRole('button', { name: 'Create' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Close' })).toBeEnabled();
  });
});
