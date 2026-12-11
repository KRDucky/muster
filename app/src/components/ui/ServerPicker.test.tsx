import { renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { useServerConnections } from '@/stores/serverStore';

const A = 'https://a.example';
vi.mock('@/services/container', () => ({
  services: () => ({
    servers: { list: async () => [{ id: A, host: 'a.example', name: 'A' }], state: () => 'authenticated', subscribe: () => () => undefined },
    communities: { listMyCommunities: async () => [] },
  }),
}));

const { useSignedInServers } = await import('./ServerPicker');

describe('signed-in servers', () => {
  it('counts a server signed in before any state change was heard (after a reload)', async () => {
    useServerConnections.setState({ states: {} });
    const client = new QueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
    const { result } = renderHook(() => useSignedInServers(), { wrapper });
    await waitFor(() => expect(result.current.map((s) => s.id)).toEqual([A]));
  });
});
