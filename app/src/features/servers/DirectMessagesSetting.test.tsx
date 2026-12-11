import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { describe, expect, it, vi } from 'vitest';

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
});
