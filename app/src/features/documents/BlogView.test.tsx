import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, DocumentNode } from '@/types/models';

const A = 'https://a.example';
const BLOG = `${A}|b1`;
const post = (id: string, extra: Partial<DocumentNode> = {}): DocumentNode => ({
  id: `${A}|${id}`, spaceId: BLOG, parentId: null, title: id, status: 'published', revision: 1, position: 0, updatedAt: '2026-12-10T00:00:00Z', publishedAt: '2026-12-10T00:00:00Z', ...extra,
});
const older = post('Patch notes', { publishedAt: '2026-11-01T00:00:00Z' });
const newer = post('Op report', { publishedAt: '2026-12-01T00:00:00Z' });
const draft = post('Next op', { status: 'draft', publishedAt: null });
let perms: string[] = [];
const documents = {
  listPosts: vi.fn(async () => [newer, older]),
  listTree: vi.fn(async () => [older, draft, newer]),
  getContent: vi.fn(async (id: string) => ({ id, markdown: `Body of ${id.split('|')[1]}`, revision: 1 })),
  createDocument: vi.fn(async (_c: string, input: { title: string }) => {
    const made = post('Fresh', { title: input.title, status: 'draft', publishedAt: null });
    documents.listTree.mockResolvedValue([older, draft, newer, made]);
    return made;
  }),
  updateDocument: vi.fn(async () => newer),
  publish: vi.fn(async () => newer),
  deleteDocument: vi.fn(async () => undefined),
  listComments: vi.fn(async () => [{ id: `${A}|c1`, authorId: null, anchor: '', body: 'Great op', createdAt: '2026-12-02T00:00:00Z' }]),
  listRevisions: vi.fn(async () => []),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    documents,
    communities: { getMyPermissions: async () => perms, listMyCommunities: async () => [], getChannels: async () => [] },
    identity: { me: async () => ({ id: `${A}|u1` }), getUsers: async () => [] },
    servers: { list: async () => [], state: () => 'authenticated' },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { BlogView } = await import('./BlogView');
const channel = { id: BLOG, name: 'dispatches', type: 'blog', communityId: `${A}|k1` } as Channel;
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><BlogView channel={channel} /></Tooltip.Provider></QueryClientProvider>);

beforeEach(() => { vi.clearAllMocks(); perms = []; documents.listTree.mockResolvedValue([older, draft, newer]); });

describe('blog', () => {
  it('lists published posts newest first with their dates', async () => {
    show();
    const list = await screen.findByRole('list', { name: 'Posts' });
    const items = within(list).getAllByRole('listitem').map((li) => li.textContent);
    expect(items[0]).toContain('Op report');
    expect(items[1]).toContain('Patch notes');
    expect(items[0]).toContain(new Date('2026-12-01T00:00:00Z').toLocaleDateString([], { dateStyle: 'medium' }));
    expect(screen.queryByText('Next op')).toBeNull();
    expect(screen.queryByRole('button', { name: 'New post' })).toBeNull();
    expect(documents.listTree).not.toHaveBeenCalled();
  });

  it('opens a post to read with its comments', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: /Op report/ }));
    expect(await screen.findByText('Body of Op report')).toBeTruthy();
    fireEvent.click(screen.getByRole('tab', { name: /^Comments/ }));
    expect(await screen.findByText('Great op')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'All posts' }));
    expect(await screen.findByRole('list', { name: 'Posts' })).toBeTruthy();
  });

  it('shows editors their drafts first, and writes a new post', async () => {
    perms = ['documents.edit'];
    show();
    const list = await screen.findByRole('list', { name: 'Posts' });
    await waitFor(() => expect(within(list).getAllByRole('listitem')[0]?.textContent).toContain('Next op'));
    expect(within(list).getAllByRole('listitem')[0]?.textContent).toContain('Draft');
    fireEvent.click(screen.getByRole('button', { name: 'New post' }));
    fireEvent.change(screen.getByLabelText('Title'), { target: { value: 'Winter campaign' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create post' }));
    await waitFor(() => expect(documents.createDocument).toHaveBeenCalledWith(BLOG, { title: 'Winter campaign' }));
    expect(await screen.findByRole('button', { name: 'Publish' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Move' })).toBeNull();
  });

  it('lets an editor unpublish a post', async () => {
    perms = ['documents.edit'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: /Op report/ }));
    fireEvent.click(await screen.findByRole('button', { name: 'Unpublish' }));
    await waitFor(() => expect(documents.updateDocument).toHaveBeenCalledWith(`${A}|Op report`, { status: 'draft' }));
  });

  it('gives posts no manual order: the blog is newest first', async () => {
    perms = ['documents.edit'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: /Op report/ }));
    expect(await screen.findByRole('button', { name: 'Unpublish' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /^Move .* (up|down)$/ })).toBeNull();
  });

  it('does not keep fetching published posts for editors, who see the whole tree', async () => {
    perms = ['documents.edit'];
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      show();
      await screen.findByRole('button', { name: 'New post' });
      const before = documents.listPosts.mock.calls.length;
      await vi.advanceTimersByTimeAsync(61_000);
      expect(documents.listPosts.mock.calls.length).toBe(before);
      expect(documents.listTree.mock.calls.length).toBeGreaterThan(1);
    } finally { vi.useRealTimers(); }
  });
});
