import { fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { describe, expect, it, vi } from 'vitest';

const A = 'https://a.example';
vi.mock('@/services/container', () => ({
  services: () => ({
    communities: { listMyCommunities: async () => [], listInstances: async () => [] },
    servers: { list: async () => [{ id: A, host: 'a.example', name: 'A' }], state: () => 'authenticated', subscribe: () => () => undefined },
  }),
  desktop: () => null,
}));

const { CommunitySwitcher } = await import('./TitleBar');

describe('community switcher', () => {
  it('offers creating a community and joining one with an invite', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><Tooltip.Provider><CommunitySwitcher /></Tooltip.Provider></QueryClientProvider>);
    fireEvent.click(screen.getByRole('button', { name: 'Switch community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Create community' }));
    expect(await screen.findByRole('dialog', { name: 'Create a community' })).toBeInTheDocument();
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    fireEvent.click(screen.getByRole('button', { name: 'Switch community' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Join with invite' }));
    expect(await screen.findByRole('dialog', { name: 'Join with an invite' })).toBeInTheDocument();
  });
});
