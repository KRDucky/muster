import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Indexer } from '@/services/types';

const discovery = {
  listIndexers: vi.fn<() => Promise<Indexer[]>>(),
  search: vi.fn(async () => []),
};
vi.mock('@/services/container', () => ({
  services: () => ({ discovery, servers: { list: async () => [] } }),
}));

let { DiscoverPanel } = await import('./DiscoverPanel');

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

  it('searches the game filter, since the text box matches only name and description', async () => {
    discovery.listIndexers.mockResolvedValue([]);
    show();
    expect(screen.getByLabelText('Search the directory')).toHaveAttribute('placeholder', 'Search servers by name or description');
    fireEvent.change(screen.getByLabelText('Game'), { target: { value: 'Arma 3' } });
    await waitFor(() => expect(discovery.search).toHaveBeenLastCalledWith(expect.objectContaining({ game: 'Arma 3' })));
  });
});

describe('DiscoverPanel without Intl.DisplayNames', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('still loads, and shows language codes', async () => {
    vi.stubGlobal('Intl', Object.create(Intl, { DisplayNames: { value: undefined } }));
    vi.resetModules();
    ({ DiscoverPanel } = await import('./DiscoverPanel'));
    discovery.listIndexers.mockResolvedValue([]);
    show();
    expect(screen.getByRole('option', { name: 'de' })).toBeInTheDocument();
  });
});
