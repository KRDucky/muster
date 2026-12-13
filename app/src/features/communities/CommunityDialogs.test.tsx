import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@/services/http/client';
import { useServerConnections } from '@/stores/serverStore';

const A = 'https://a.example';
const C = 'https://c.example';
const remember = vi.fn(async (input: string) => ({ id: input, host: new URL(input).host }));
const communities = {
  createCommunity: vi.fn(),
  createChannel: vi.fn(),
  listKinds: vi.fn(),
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

const { CreateCommunityDialog, JoinCommunityDialog, InviteDialog } = await import('./CommunityDialogs');
const { STARTER_KINDS } = await import('@/mocks/starterKinds');

function show(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
}

describe('community dialogs', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    communities.listKinds.mockResolvedValue(STARTER_KINDS);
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
    expect(communities.createCommunity).toHaveBeenCalledWith(A, { name: 'Heresy', tag: 'TOOLONG', description: '', kind: 'milsim' });
  });

  it('creates once, however fast the form is sent twice', async () => {
    communities.createCommunity.mockReturnValue(new Promise(() => {}));
    show(<CreateCommunityDialog open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Hangar' } });
    fireEvent.change(screen.getByLabelText('Tag'), { target: { value: 'HG' } });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    const form = screen.getByRole('button', { name: 'Create' }).closest('form')!;
    // Both land before React renders the busy state.
    act(() => { fireEvent.submit(form); fireEvent.submit(form); });
    await waitFor(() => expect(communities.createCommunity).toHaveBeenCalled());
    expect(communities.createCommunity).toHaveBeenCalledTimes(1);
  });

  it('joins once, however fast the form is sent twice', async () => {
    communities.joinByInvite.mockReturnValue(new Promise(() => {}));
    show(<JoinCommunityDialog open onOpenChange={() => {}} />);
    fireEvent.change(screen.getByLabelText('Invite link or code'), { target: { value: `${A}/invite/AbC123` } });
    const form = screen.getByRole('button', { name: 'Join' }).closest('form')!;
    // Both land before React renders the busy state.
    act(() => { fireEvent.submit(form); fireEvent.submit(form); });
    await waitFor(() => expect(communities.joinByInvite).toHaveBeenCalled());
    expect(communities.joinByInvite).toHaveBeenCalledTimes(1);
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

  const preview = () => within(screen.getByRole('list', { name: "You'll start with" }));
  const pressed = (name: string) => screen.getByRole('button', { name: new RegExp(`^${name}`) }).getAttribute('aria-pressed');

  it('offers the server\'s kinds with Milsim unit picked, and previews its channels', async () => {
    fillCreate();
    await screen.findByRole('button', { name: /^Friends/ });
    for (const name of ['Milsim unit', 'Gaming clan', 'Friends', 'Community or creator', 'Blank']) expect(screen.getByRole('button', { name: new RegExp(`^${name}`) })).toBeTruthy();
    expect(pressed('Milsim unit')).toBe('true');
    expect(preview().getByText('command net')).toBeTruthy();
  });

  it('previews exactly what the picked kind makes, and sends it', async () => {
    communities.createCommunity.mockResolvedValue(made);
    fillCreate();
    fireEvent.click(await screen.findByRole('button', { name: /^Friends/ }));
    expect(pressed('Friends')).toBe('true');
    expect(preview().getAllByRole('listitem').map((li) => li.textContent?.trim())).toEqual(['Hangout', 'general', 'media', 'hangout']);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(communities.createCommunity).toHaveBeenCalledWith(A, { name: 'Hangar', tag: 'HG', description: '', kind: 'friends' }));
    expect(communities.createChannel).not.toHaveBeenCalled();
  });

  it('still creates when the server has no kinds to offer: Blank only, with a note', async () => {
    communities.listKinds.mockRejectedValue(new ApiError('not_found', 'Not found', 404));
    communities.createCommunity.mockResolvedValue(made);
    fillCreate();
    expect(await screen.findByText("Starter layouts aren't available from this server.")).toBeTruthy();
    expect(screen.queryByRole('button', { name: /^Milsim unit/ })).toBeNull();
    expect(pressed('Blank')).toBe('true');
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(communities.createCommunity).toHaveBeenCalledWith(A, { name: 'Hangar', tag: 'HG', description: '', kind: 'blank' }));
  });

  it('keeps the picked kind and the fields after the server refuses', async () => {
    communities.createCommunity.mockRejectedValue(new ApiError('validation_failed', 'Check the fields.', 400, { tag: 'Use 1–4 letters or digits.' }));
    fillCreate();
    fireEvent.click(await screen.findByRole('button', { name: /^Gaming clan/ }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await screen.findByText('Use 1–4 letters or digits.');
    expect(pressed('Gaming clan')).toBe('true');
    expect(screen.getByLabelText('Name')).toHaveValue('Hangar');
    expect(screen.getByLabelText('Tag')).toHaveValue('HG');
  });

  it('starts blank again after a community is made, though it stays mounted', async () => {
    communities.createCommunity.mockResolvedValue({ id: `${A}|k9`, name: 'Hangar' });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const ui = (open: boolean) => <QueryClientProvider client={client}><CreateCommunityDialog open={open} onOpenChange={vi.fn()} /></QueryClientProvider>;
    const { rerender } = render(ui(true));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Hangar' } });
    fireEvent.change(screen.getByLabelText('Tag'), { target: { value: 'HG' } });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled());
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    await waitFor(() => expect(communities.createCommunity).toHaveBeenCalled());
    rerender(ui(false));
    rerender(ui(true));
    await waitFor(() => expect(screen.getByLabelText('Name')).toHaveValue(''));
    expect(screen.getByLabelText('Tag')).toHaveValue('');
  });

  it('shows invite field errors under their fields', async () => {
    communities.createInvite.mockRejectedValue(new ApiError('validation_failed', 'Check the fields.', 400, { maxUses: 'Use 1 to 1000.', expiresInHours: 'Use 1 to 720 hours.' }));
    show(<InviteDialog communityId={`${A}|k1`} open onOpenChange={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Create invite link' }));
    await screen.findByText('Use 1 to 1000.');
    expect(screen.getByLabelText('Uses')).toHaveAccessibleDescription(/Use 1 to 1000\./);
    expect(screen.getByLabelText('Expires after (hours)')).toHaveAccessibleDescription(/Use 1 to 720 hours\./);
  });
});
