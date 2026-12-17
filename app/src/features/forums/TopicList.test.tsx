import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useUi } from '@/stores/uiStore';
import type { Channel, ForumTopic, GameGroup, TopicListing, User } from '@/types/models';

const A = 'https://a.example';
const K = `${A}|k1`;
const forum = { id: `${A}|f1`, name: 'off-topic', type: 'forum', topic: '', communityId: K, groupId: null, categoryId: `${A}|cat1`, archived: false } as unknown as Channel;
const groups = [{ id: `${K}#community`, communityId: K, name: 'Community', game: null, categories: [{ id: `${A}|cat1`, name: 'Community', channelIds: [forum.id] }] }] as GameGroup[];
const people: User[] = ['Quill', 'Jun', 'Ana', 'Dex'].map((n) => ({ id: `${A}|${n.toLowerCase()}`, handle: n.toLowerCase(), instanceHost: 'a.example', displayName: n, presence: 'online', activity: null }));
const topic = (id: string, extra: Partial<ForumTopic> = {}): ForumTopic => ({
  id: `${A}|${id}`, channelId: forum.id, title: `Topic ${id}`, tags: [], authorId: `${A}|quill`, replyCount: 0, lastActivityAt: '2026-12-16T10:00:00Z',
  pinned: false, locked: false, preview: `Preview of ${id}`, lastPostNumber: 1, lastPosterId: `${A}|quill`, recentRepliers: [], replierCount: 0,
  unread: false, firstUnreadNumber: null, firstUnreadPage: null, ...extra,
});
let pages: Record<number, TopicListing> = {};
const TAGS = ['hardware', 'music'];
const listTopics = vi.fn(async (_c: string, page: number, tag?: string | null): Promise<TopicListing> => {
  if (tag) return { items: [topic(`tagged-${tag}`, { title: `Only ${tag}`, tags: [tag] })], tags: TAGS, page, pageCount: 1, total: 1 };
  return pages[page] ?? { items: [], tags: TAGS, page, pageCount: 1, total: 0 };
});
const createThread = vi.fn(async (_c: string, input: { title: string }) => topic('new', { title: input.title }));

vi.mock('@/services/container', () => ({
  services: () => ({
    collaboration: { listTopics, createThread },
    communities: { getGroups: async () => groups, listMyCommunities: async () => [] },
    identity: { getUsers: async (ids: string[]) => people.filter((u) => ids.includes(u.id)) },
  }),
}));
const actions = { openForumBoard: vi.fn() };
vi.mock('@/features/workspaces/actions', () => actions);
vi.mock('./TopicPage', async () => {
  const { useState } = await vi.importActual<typeof import('react')>('react');
  return {
    // Like the real page, it keeps the page and post it was opened at.
    TopicPage: (p: { threadId: string; page: number; focusPost?: number; onBack: () => void }) => {
      const [at] = useState({ page: p.page, post: p.focusPost });
      return <div><span data-testid="topic-page">{`${p.threadId} page ${at.page} post ${at.post ?? '-'}`}</span><button type="button" onClick={p.onBack}>Back</button></div>;
    },
  };
});
const { TopicList } = await import('./TopicList');

const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><TopicList channel={forum} /></Tooltip.Provider></QueryClientProvider>);
const opened = () => screen.findByTestId('topic-page').then((e) => e.textContent);

beforeEach(() => {
  vi.clearAllMocks();
  pages = { 1: { items: [
    topic('rules', { pinned: true, title: 'Read this first' }),
    topic('headset', { title: 'Best headset under $100?', tags: ['hardware'], replyCount: 44, lastPostNumber: 45, lastPosterId: `${A}|jun`,
      recentRepliers: [`${A}|jun`, `${A}|ana`, `${A}|dex`], replierCount: 14, unread: true, firstUnreadNumber: 45, firstUnreadPage: 3 }),
    topic('patch', { title: 'Old patch notes', locked: true, replyCount: 19, lastPostNumber: 20 }),
  ], tags: TAGS, page: 1, pageCount: 2, total: 26 }, 2: { items: [topic('later', { title: 'On page two' })], tags: TAGS, page: 2, pageCount: 2, total: 26 } };
});

describe('TopicList', () => {
  it('shows each topic as a card: preview, tags, repliers, replies and last poster', async () => {
    show();
    const card = await screen.findByRole('article', { name: 'Best headset under $100?' });
    expect(card.textContent).toContain('Preview of headset');
    expect(card.textContent).toContain('hardware');
    expect(card.textContent).toContain('44 replies');
    await waitFor(() => expect(card.textContent).toContain('Jun, Ana and 12 others'));
    expect(card.textContent).toContain('Jun ·');
    expect(within(card).getByText('New posts')).toBeTruthy();
  });

  it("puts each of the three latest repliers' own initials on the card", async () => {
    show();
    const card = await screen.findByRole('article', { name: 'Best headset under $100?' });
    await waitFor(() => expect([...card.querySelectorAll('.mu-topic-repliers .mu-avatar')].map((a) => a.textContent)).toEqual(['JU', 'AN', 'DE']));
  });

  it('puts pinned topics in their own block on top', async () => {
    show();
    const pinned = await screen.findByRole('region', { name: 'Pinned' });
    expect(within(pinned).getByRole('article', { name: 'Read this first' })).toBeTruthy();
    const rest = screen.getByRole('region', { name: 'Topics' });
    expect(within(rest).queryByRole('article', { name: 'Read this first' })).toBeNull();
    expect(within(rest).getByRole('article', { name: 'Old patch notes' })).toBeTruthy();
  });

  it('marks locked topics', async () => {
    show();
    const card = await screen.findByRole('article', { name: 'Old patch notes' });
    expect(within(card).getByLabelText('Locked')).toBeTruthy();
  });

  it('shows page links on a topic with more than one page, each opening that page', async () => {
    show();
    const long = await screen.findByRole('article', { name: 'Best headset under $100?' });
    expect(within(long).getAllByRole('button', { name: /^Page \d of this topic$/ }).map((b) => b.textContent)).toEqual(['1', '2', '3']);
    expect(within(screen.getByRole('article', { name: 'Old patch notes' })).queryByRole('button', { name: /of this topic$/ })).toBeNull();
    fireEvent.click(within(long).getByRole('button', { name: 'Page 2 of this topic' }));
    expect(await opened()).toBe(`${A}|headset page 2 post -`);
  });

  it('opens an unread topic at the page and post of its first unread post', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Best headset under $100?' }));
    expect(await opened()).toBe(`${A}|headset page 3 post 45`);
  });

  it('opens at the page the server counted, not one worked out from the number', async () => {
    pages[1]!.items[1] = { ...pages[1]!.items[1]!, firstUnreadPage: 2 };
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Best headset under $100?' }));
    expect(await opened()).toBe(`${A}|headset page 2 post 45`);
  });

  it('opens a read topic at its first page, and goes back to the list', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Old patch notes' }));
    expect(await opened()).toBe(`${A}|patch page 1 post -`);
    fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(await screen.findByRole('article', { name: 'Old patch notes' })).toBeTruthy();
  });

  it('goes to the last page when its page is gone (topics deleted)', async () => {
    show();
    await screen.findByRole('article', { name: 'Old patch notes' });
    pages[2] = { items: [], tags: TAGS, page: 2, pageCount: 1, total: 3 };
    fireEvent.click(screen.getByRole('button', { name: 'Page 2' }));
    await waitFor(() => expect(listTopics).toHaveBeenLastCalledWith(forum.id, 1, null));
    expect(await screen.findByRole('article', { name: 'Old patch notes' })).toBeTruthy();
  });

  it('moves between pages of topics', async () => {
    show();
    await screen.findByRole('article', { name: 'Old patch notes' });
    fireEvent.click(screen.getByRole('button', { name: 'Page 2' }));
    expect(await screen.findByRole('article', { name: 'On page two' })).toBeTruthy();
    expect(listTopics).toHaveBeenLastCalledWith(forum.id, 2, null);
    expect(screen.queryByRole('button', { name: 'Next page' })).toBeNull();
  });

  it("filters by any of the forum's tags across every page, from page 1, and All clears it", async () => {
    show();
    await screen.findByRole('article', { name: 'Old patch notes' });
    fireEvent.click(screen.getByRole('button', { name: 'Page 2' }));
    await screen.findByRole('article', { name: 'On page two' });
    // "music" is on no topic of this page: the chips are the forum's tags, not the page's.
    fireEvent.click(screen.getByRole('button', { name: 'music' }));
    expect(await screen.findByRole('article', { name: 'Only music' })).toBeTruthy();
    expect(listTopics).toHaveBeenLastCalledWith(forum.id, 1, 'music');
    expect(screen.getByRole('button', { name: 'music' }).getAttribute('aria-pressed')).toBe('true');
    fireEvent.click(screen.getByRole('button', { name: 'All' }));
    expect(await screen.findByRole('article', { name: 'Old patch notes' })).toBeTruthy();
    expect(listTopics).toHaveBeenLastCalledWith(forum.id, 1, null);
  });

  it('shows where the forum is, and the Forum crumb opens its board', async () => {
    show();
    const crumbs = await screen.findByRole('navigation', { name: 'Breadcrumb' });
    await waitFor(() => expect(crumbs.textContent).toBe('Forum›Community›off-topic'));
    fireEvent.click(within(crumbs).getByRole('button', { name: 'Forum' }));
    expect(actions.openForumBoard).toHaveBeenCalledWith(K, `${K}#community`);
  });

  it('starts a new topic and opens it', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'New topic' }));
    fireEvent.change(screen.getByLabelText('Title'), { target: { value: 'Raid night' } });
    fireEvent.change(screen.getByLabelText('Opening post'), { target: { value: 'Friday at 8' } });
    fireEvent.click(screen.getByRole('button', { name: 'Post topic' }));
    await waitFor(() => expect(createThread).toHaveBeenCalledWith(forum.id, { title: 'Raid night', tags: [], body: 'Friday at 8' }));
    expect(await opened()).toBe(`${A}|new page 1 post -`);
  });
});

describe('pageList', () => {
  it('keeps the first, last, current and its neighbours, with gaps between', async () => {
    const { pageList } = await import('./Pages');
    expect(pageList(1, 1)).toEqual([1]);
    expect(pageList(1, 3)).toEqual([1, 2, 3]);
    expect(pageList(5, 9)).toEqual([1, '…', 4, 5, 6, '…', 9]);
    expect(pageList(2, 9)).toEqual([1, 2, 3, '…', 9]);
  });
});

describe('a post opened from elsewhere', () => {
  beforeEach(() => { vi.clearAllMocks(); pages = { 1: { items: [topic('t1')], tags: [], page: 1, pageCount: 1, total: 1 } }; });

  it('opens the topic at its page, at the post (a link or a notification)', async () => {
    useUi.setState({ forumFocus: { channelId: forum.id, threadId: `${A}|t9`, page: 3, postNumber: 45, at: Date.now() } });
    show();
    expect((await screen.findByTestId('topic-page')).textContent).toBe(`${A}|t9 page 3 post 45`);
    expect(useUi.getState().forumFocus).toBeNull();
  });

  it('opens a second post on the same page of the open topic', async () => {
    useUi.setState({ forumFocus: { channelId: forum.id, threadId: `${A}|t9`, page: 3, postNumber: 45, at: Date.now() } });
    show();
    expect((await screen.findByTestId('topic-page')).textContent).toBe(`${A}|t9 page 3 post 45`);
    act(() => useUi.setState({ forumFocus: { channelId: forum.id, threadId: `${A}|t9`, page: 3, postNumber: 50, at: Date.now() } }));
    expect((await screen.findByTestId('topic-page')).textContent).toBe(`${A}|t9 page 3 post 50`);
  });

  it('drops a focus left over from long ago instead of jumping to it', async () => {
    useUi.setState({ forumFocus: { channelId: forum.id, threadId: `${A}|t9`, page: 3, postNumber: 45, at: Date.now() - 60_000 } });
    show();
    await screen.findByText('Topic t1');
    expect(screen.queryByTestId('topic-page')).toBeNull();
    expect(useUi.getState().forumFocus).toBeNull();
  });

  it("leaves another forum's post alone", async () => {
    useUi.setState({ forumFocus: { channelId: `${A}|f2`, threadId: `${A}|t9`, page: 3, postNumber: 45, at: Date.now() } });
    show();
    await screen.findByText('Topic t1');
    expect(screen.queryByTestId('topic-page')).toBeNull();
    expect(useUi.getState().forumFocus).not.toBeNull();
  });
});

