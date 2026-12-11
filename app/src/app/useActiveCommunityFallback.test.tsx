import { renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useUi } from '@/stores/uiStore';

const listMyCommunities = vi.fn();
vi.mock('@/services/container', () => ({ services: () => ({ communities: { listMyCommunities } }) }));
const { useActiveCommunityFallback } = await import('./useActiveCommunityFallback');

const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>;

describe('active community fallback', () => {
  beforeEach(() => vi.clearAllMocks());

  it('moves off a community this client is not in to the first one it is in', async () => {
    useUi.getState().set({ activeCommunityId: 'vgc' });
    listMyCommunities.mockResolvedValue([{ id: 'https://a.example|k1' }, { id: 'https://a.example|k2' }]);
    renderHook(() => useActiveCommunityFallback(), { wrapper });
    await waitFor(() => expect(useUi.getState().activeCommunityId).toBe('https://a.example|k1'));
  });

  it('keeps a community the client is in', async () => {
    useUi.getState().set({ activeCommunityId: 'https://a.example|k2' });
    listMyCommunities.mockResolvedValue([{ id: 'https://a.example|k1' }, { id: 'https://a.example|k2' }]);
    renderHook(() => useActiveCommunityFallback(), { wrapper });
    await waitFor(() => expect(listMyCommunities).toHaveBeenCalled());
    expect(useUi.getState().activeCommunityId).toBe('https://a.example|k2');
  });

  it('clears it when the client is in no community', async () => {
    useUi.getState().set({ activeCommunityId: 'vgc' });
    listMyCommunities.mockResolvedValue([]);
    renderHook(() => useActiveCommunityFallback(), { wrapper });
    await waitFor(() => expect(useUi.getState().activeCommunityId).toBe(''));
  });
});
