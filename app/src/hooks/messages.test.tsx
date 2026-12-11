import { describe, expect, it, vi } from 'vitest';
import { act, renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import type { Message } from '@/types/models';

const listMessages = vi.fn();
const search = vi.fn(async () => [] as Message[]);
vi.mock('@/services/container', () => ({ services: () => ({ messaging: { listMessages, search } }) }));
const { searchText, useMessageSearch, useMessages } = await import('./queries');

const msg = (id: string): Message => ({
  id, channelId: 'c', authorId: 'u', body: id, markup: 'markdown', createdAt: '2026-12-11T10:00:00Z', editedAt: null,
  replyToId: null, threadReplyCount: 0, pinned: false, reactions: [], attachments: [], embeds: [],
});
const wrapper = ({ children }: { children: ReactNode }) => (
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{children}</QueryClientProvider>
);

describe('message hooks', () => {
  it('lists messages oldest first across pages', async () => {
    listMessages.mockImplementation(async (_ch: string, cursor?: string) => (cursor === 'c2'
      ? { items: [msg('m1')], nextCursor: null } : { items: [msg('m3'), msg('m2')], nextCursor: 'c2' }));
    const { result } = renderHook(() => useMessages('c'), { wrapper });
    await waitFor(() => expect(result.current.data?.items.map((m) => m.id)).toEqual(['m2', 'm3']));
    expect(result.current.hasNextPage).toBe(true);
    await act(() => result.current.fetchNextPage());
    await waitFor(() => expect(result.current.data?.items.map((m) => m.id)).toEqual(['m1', 'm2', 'm3']));
    expect(result.current.hasNextPage).toBe(false);
    expect(listMessages).toHaveBeenLastCalledWith('c', 'c2');
  });

  it('does not search for blank or overlong text', async () => {
    renderHook(() => useMessageSearch('c', '   '), { wrapper });
    renderHook(() => useMessageSearch('c', 'x'.repeat(201)), { wrapper });
    renderHook(() => useMessageSearch('c', 'a\nb'), { wrapper });
    await new Promise((r) => setTimeout(r, 20));
    expect(search).not.toHaveBeenCalled();
    expect(searchText('x'.repeat(201))).toEqual({ problem: 'Search text can be at most 200 characters.' });
    expect(searchText('a\nb')).toEqual({ problem: 'Search text must be on one line.' });
    expect(searchText('  ')).toEqual({ problem: '' });
  });

  it('searches with trimmed text', async () => {
    const { result } = renderHook(() => useMessageSearch('c', ' ops '), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(search).toHaveBeenCalledWith('c', 'ops');
  });
});
