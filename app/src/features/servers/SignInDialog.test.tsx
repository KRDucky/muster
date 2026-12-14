import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const CODE = '0123456789abcdef0123456789abcdef';
const accounts = { register: vi.fn(), signIn: vi.fn() };
const communities = { joinByInvite: vi.fn() };
const policy = { registration: 'application' };
vi.mock('@/services/container', () => ({
  services: () => ({
    accounts,
    communities,
    servers: {
      list: async () => [{ id: A, host: 'a.example', name: 'A' }],
      capabilities: async () => ({ registration: policy.registration, instance: { name: 'Muster', description: '', accentColor: null } }),
      state: () => 'signed-out',
      subscribe: () => () => undefined,
    },
  }),
}));

const { SignInDialog } = await import('./SignInDialog');

function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><SignInDialog /></QueryClientProvider>);
}

describe('sign-in from an invite', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useServerConnections.setState({ states: { [A]: 'signed-out' }, signInFor: null, signInInvite: null });
    useUi.setState({ activeCommunityId: '' });
    policy.registration = 'application';
  });

  it('a signed-out visitor sees the community and a filled sign-up form', async () => {
    useServerConnections.getState().openInvite(A, { code: CODE, communityName: 'Weekend Wing' });
    show();
    expect(await screen.findByRole('heading', { name: "You're invited to Weekend Wing" })).toBeInTheDocument();
    expect(screen.getByLabelText(/Invite code/)).toHaveValue(CODE);
    expect(screen.getByLabelText('Username')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Create account' })).toBeInTheDocument();
    // The invite is the approval: nothing to tell the administrators.
    expect(await screen.findByText(/An invite makes the account active at once/)).toBeInTheDocument();
    expect(screen.queryByLabelText(/Message to the administrators/)).toBeNull();
  });

  it('registering with a community code opens the community joined', async () => {
    accounts.register.mockResolvedValue({ kind: 'ok', account: { id: 'u1' } });
    communities.joinByInvite.mockResolvedValue({ id: `${A}|k1`, instanceId: A, name: 'Weekend Wing' });
    useServerConnections.getState().openInvite(A, { code: CODE, communityName: 'Weekend Wing' });
    show();
    await screen.findByRole('heading', { name: "You're invited to Weekend Wing" });
    fireEvent.change(screen.getByLabelText('Username'), { target: { value: 'newbie' } });
    fireEvent.change(screen.getByLabelText('Display name'), { target: { value: 'Newbie' } });
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'a long enough password' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create account' }));
    await waitFor(() => expect(useUi.getState().activeCommunityId).toBe(`${A}|k1`));
    expect(accounts.register).toHaveBeenCalledWith(A, expect.objectContaining({ inviteCode: CODE }));
    expect(communities.joinByInvite).toHaveBeenCalledWith(CODE, A);
    expect(useServerConnections.getState().signInFor).toBeNull();
  });

  it('on a server that takes no sign-ups, an invite opens sign-in for existing accounts', async () => {
    policy.registration = 'closed';
    useServerConnections.getState().openInvite(A, { code: CODE, communityName: 'Weekend Wing' });
    show();
    expect(await screen.findByRole('heading', { name: 'Sign in to join Weekend Wing' })).toBeInTheDocument();
    expect(screen.getByText('Accounts on a.example are created by the administrator.')).toBeInTheDocument();
    expect(screen.queryByLabelText('Display name')).toBeNull();
  });

  it('registers once, however fast the form is sent twice', async () => {
    accounts.register.mockReturnValue(new Promise(() => {}));
    useServerConnections.getState().openInvite(A, { code: CODE, communityName: 'Weekend Wing' });
    show();
    await screen.findByRole('heading', { name: "You're invited to Weekend Wing" });
    fireEvent.change(screen.getByLabelText('Username'), { target: { value: 'newbie' } });
    fireEvent.change(screen.getByLabelText('Display name'), { target: { value: 'Newbie' } });
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'a long enough password' } });
    const form = screen.getByRole('button', { name: 'Create account' }).closest('form')!;
    act(() => { fireEvent.submit(form); fireEvent.submit(form); });
    await waitFor(() => expect(accounts.register).toHaveBeenCalled());
    expect(accounts.register).toHaveBeenCalledTimes(1);
  });
});
