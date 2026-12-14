import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { describe, expect, it, vi } from 'vitest';
import { ApiError } from '@/services/http/client';

const A = 'https://a.example';
const accounts = { directMessages: vi.fn(async () => ({ acceptNew: true })), setDirectMessages: vi.fn(async () => undefined) };
vi.mock('@/services/container', () => ({ services: () => ({ accounts }) }));

const { DirectMessagesSetting } = await import('./AccountSettings');

describe('direct messages setting', () => {
  it('shows the server value and turns new conversations off on that server', async () => {
    render(<QueryClientProvider client={new QueryClient()}><DirectMessagesSetting serverId={A} host="a.example" /></QueryClientProvider>);
    const box = await screen.findByRole('checkbox', { name: 'Accept new direct messages on a.example' });
    await waitFor(() => expect(box).toBeChecked());
    fireEvent.click(box);
    await waitFor(() => expect(accounts.setDirectMessages).toHaveBeenCalledWith(A, false));
  });

  it('turns at once, and back with the reason when the server refuses', async () => {
    let refuse: (e: Error) => void = () => {};
    accounts.setDirectMessages.mockImplementationOnce(() => new Promise((_, reject) => { refuse = reject; }));
    render(<QueryClientProvider client={new QueryClient()}><DirectMessagesSetting serverId={A} host="a.example" /></QueryClientProvider>);
    const box = await screen.findByRole('checkbox', { name: 'Accept new direct messages on a.example' });
    await waitFor(() => expect(box).toBeChecked());
    fireEvent.click(box);
    // Before the server has answered.
    await waitFor(() => expect(box).not.toBeChecked());
    await act(async () => { refuse(new ApiError('rate_limited', 'Too many changes. Try again in a minute.', 429)); });
    await waitFor(() => expect(box).toBeChecked());
    expect(screen.getByRole('alert').textContent).toContain('Too many changes.');
  });

  it("says why the setting can't be read, instead of a silent disabled box", async () => {
    accounts.directMessages.mockRejectedValueOnce(new Error('Server unavailable'));
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><DirectMessagesSetting serverId={A} host="a.example" /></QueryClientProvider>);
    expect((await screen.findByRole('alert')).textContent).toContain('Server unavailable');
    expect(screen.getByRole('button', { name: 'Try again' })).toBeTruthy();
  });
});
