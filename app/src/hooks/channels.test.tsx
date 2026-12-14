import { describe, expect, it, vi } from 'vitest';
import { act, renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import type { Channel } from '@/types/models';

const K = 'https://a.example|k1';
const ch = (id: string, communityId = K) => ({ id: `https://a.example|${id}`, communityId, name: id, type: 'text' }) as Channel;
let listed = [ch('c1'), ch('c2')];
const getChannels = vi.fn(async () => listed);
const getChannel = vi.fn(async (id: string) => {
  const found = listed.find((c) => c.id === id);
  if (!found) throw new Error('This channel no longer exists or you cannot see it.');
  return found;
});
vi.mock('@/services/container', () => ({ services: () => ({ communities: { getChannels, getChannel } }) }));
const { qk, useChannel, useChannels } = await import('./queries');

describe('channel hooks', () => {
  it("a channel gone from its community's list is dropped from the cache, and an open one is asked again", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
    const c1 = ch('c1').id;
    const c2 = ch('c2').id;
    const elsewhere = 'https://b.example|x';
    // c1 is open in a panel; c2 was seen once, and its panel is closed.
    client.setQueryData(qk.channel(c2), ch('c2'));
    client.setQueryData(qk.channel(elsewhere), { ...ch('x', 'https://b.example|k9'), id: elsewhere });
    const open = renderHook(() => useChannel(c1), { wrapper });
    // Read isError too: a query result re-renders only for the fields read.
    await waitFor(() => expect([open.result.current.data?.id, open.result.current.isError]).toEqual([c1, false]));
    const list = renderHook(() => useChannels(K), { wrapper });
    await waitFor(() => expect(list.result.current.data).toHaveLength(2));

    listed = [];
    await act(() => client.invalidateQueries({ queryKey: qk.channels(K) }));
    await waitFor(() => expect(open.result.current.isError).toBe(true));
    expect(getChannel).toHaveBeenCalledTimes(2);
    expect(client.getQueryData(qk.channel(c2))).toBeUndefined();
    // Another community's channels are left alone.
    expect(client.getQueryData(qk.channel(elsewhere))).toBeDefined();
  });
});
