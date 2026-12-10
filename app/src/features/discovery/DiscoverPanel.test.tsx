import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Indexer } from '@/services/types';

const discovery = {
  listIndexers: vi.fn<() => Promise<Indexer[]>>(),
  search: vi.fn(async () => []),
};
vi.mock('@/services/container', () => ({
  services: () => ({ discovery, servers: { list: async () => [] } }),
}));

const { DiscoverPanel } = await import('./DiscoverPanel');

function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><DiscoverPanel /></QueryClientProvider>);
}

describe('DiscoverPanel directory', () => {
  beforeEach(() => vi.clearAllMocks());

  it('says no indexer is enabled only once the indexer list has loaded', async () => {
    discovery.listIndexers.mockReturnValue(new Promise(() => {})); // still loading
    show();
    expect(await screen.findByText('No servers match')).toBeInTheDocument();
    expect(screen.queryByText('No indexers enabled')).not.toBeInTheDocument();
  });

  it('does not claim none is enabled when the indexer list failed to load', async () => {
    discovery.listIndexers.mockRejectedValue(new Error('storage unavailable'));
    show();
    expect(await screen.findByText('No servers match')).toBeInTheDocument();
    expect(screen.queryByText('No indexers enabled')).not.toBeInTheDocument();
  });

  it('explains indexers when none is enabled', async () => {
    discovery.listIndexers.mockResolvedValue([{ id: 'x', host: 'x.example', name: 'x.example', enabled: false }]);
    show();
    expect(await screen.findByText('No indexers enabled')).toBeInTheDocument();
  });
});
