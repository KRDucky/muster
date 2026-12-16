import { describe, expect, it, vi } from 'vitest';
import { renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';

const never = new Promise<never>(() => undefined);
const listTopics = vi.fn(async (ch: string) => (ch === 'f1' ? { items: [{ id: 't1' }], tags: [], page: 1, pageCount: 1, total: 1 } : never));
const getTopicPage = vi.fn(async (id: string, page: number) => (id === 't1' || page === 1 ? { thread: { id }, posts: [], authors: {}, page, pageCount: 2, total: 21, previousNumber: null } : never));
vi.mock('@/services/container', () => ({ services: () => ({ collaboration: { listTopics, getTopicPage } }) }));
const { useTopicPage, useTopics } = await import('./queries');

const wrapper = () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
};

describe('forum hooks while the next page loads', () => {
  it("never show another forum's topics", async () => {
    const hook = renderHook(({ ch }) => useTopics(ch, 1), { wrapper: wrapper(), initialProps: { ch: 'f1' } });
    await waitFor(() => expect(hook.result.current.data).toBeTruthy());
    hook.rerender({ ch: 'f2' });
    expect(hook.result.current.data).toBeUndefined();
  });

  it("never show another tag's topics", async () => {
    const hook = renderHook(({ tag }) => useTopics('f1', 1, tag), { wrapper: wrapper(), initialProps: { tag: null as string | null } });
    await waitFor(() => expect(hook.result.current.data).toBeTruthy());
    listTopics.mockImplementationOnce(async () => never);
    hook.rerender({ tag: 'Bug' });
    expect(hook.result.current.data).toBeUndefined();
  });

  it("never show another topic's posts, but keep this topic's page while the next loads", async () => {
    const hook = renderHook(({ id, page }) => useTopicPage(id, page), { wrapper: wrapper(), initialProps: { id: 't1', page: 1 } });
    await waitFor(() => expect(hook.result.current.data).toBeTruthy());
    hook.rerender({ id: 't1', page: 2 });
    expect(hook.result.current.data?.thread.id).toBe('t1');
    hook.rerender({ id: 't2', page: 2 });
    expect(hook.result.current.data).toBeUndefined();
  });
});
