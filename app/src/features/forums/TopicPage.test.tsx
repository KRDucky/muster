import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, Community, ForumPost, ForumThread, ForumTopicPage, User } from '@/types/models';
import { useUi } from '@/stores/uiStore';
import { quoteFor } from '@/features/messaging/markup';

const A = 'https://a.example';
const T = `${A}|t1`;
const people: User[] = [
  { id: `${A}|u1`, handle: 'alice', instanceHost: 'a.example', displayName: 'Alice', presence: 'online', activity: null },
  { id: `${A}|u2`, handle: 'bob', instanceHost: 'a.example', displayName: 'Bob', presence: 'online', activity: null },
];
let role: Community['myRole'] = 'Member';
const thread = (extra: Partial<ForumThread> = {}): ForumThread => ({ id: T, channelId: `${A}|f1`, title: 'Loadouts', tags: ['Guide'], authorId: `${A}|u2`, replyCount: 2, lastActivityAt: '2026-12-11T10:00:00Z', pinned: false, locked: false, ...extra });
const post = (n: number, extra: Partial<ForumPost> = {}): ForumPost => ({ id: `${A}|p${n}`, threadId: T, number: n, authorId: `${A}|u2`, body: `Body of ${n}`, markup: 'markdown', createdAt: '2026-12-11T10:00:00Z', editedAt: null, replyToId: null, ...extra });
const topicPage = (posts: ForumPost[], extra: Partial<ForumTopicPage> = {}): ForumTopicPage => ({
  thread: thread(), posts, authors: { [`${A}|u2`]: { postCount: 38, joinedAt: '2026-11-03T10:00:00Z' } }, previousNumber: null, page: 1, pageCount: 1, total: posts.length, ...extra,
});
const collaboration = {
  getTopicPage: vi.fn(async (_t: string, page: number) => topicPage([post(1), post(3)], { page })),
  markTopicRead: vi.fn(async () => undefined),
  reply: vi.fn(async () => post(41)),
  locatePost: vi.fn(async () => ({ threadId: T, channelId: `${A}|f1`, postNumber: 41, page: 3 })),
  updateThread: vi.fn(async () => thread()),
  deleteThread: vi.fn(async () => undefined),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    collaboration,
    identity: { me: async () => people[0], getUsers: async (ids: string[]) => people.filter((u) => ids.includes(u.id)) },
    communities: { listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: role }], getGroups: async () => [] },
    files: { listEmotes: async () => [], emoteImage: async () => new Blob() },
  }),
}));
vi.mock('@/features/workspaces/actions', () => ({ openForumBoard: vi.fn() }));
const { TopicPage } = await import('./TopicPage');

const channel = { id: `${A}|f1`, name: 'guides', type: 'forum', communityId: `${A}|k1` } as Channel;
const onBack = vi.fn();
const show = (props: { page?: number; focusPost?: number } = {}) => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <Tooltip.Provider><TopicPage threadId={T} channel={channel} page={props.page ?? 1} focusPost={props.focusPost} onBack={onBack} /></Tooltip.Provider>
  </QueryClientProvider>,
);
const writeText = vi.fn(async () => undefined);
let scrolled: Element[] = [];

beforeEach(() => {
  vi.clearAllMocks();
  collaboration.getTopicPage.mockImplementation(async (_t: string, page: number) => topicPage([post(1), post(3)], { page }));
  role = 'Member';
  scrolled = [];
  useUi.setState({ toasts: [] });
  Object.assign(navigator, { clipboard: { writeText } });
  Element.prototype.scrollIntoView = function (this: Element) { scrolled.push(this); };
});
afterEach(() => { delete (Element.prototype as Partial<Element>).scrollIntoView; });

describe('topic page', () => {
  it('shows a line for each removed post between two listed ones', async () => {
    show();
    await screen.findByText('Body of 3');
    expect(screen.getByText('Post #2 removed')).toBeTruthy();
    expect(screen.queryByText('Post #1 removed')).toBeNull();
  });

  it("shows the author's post count and when they joined in the strip", async () => {
    show();
    const first = await screen.findByRole('article', { name: 'Post #1 by Bob' });
    expect(within(first).getByText('38 posts · joined Nov 2026')).toBeTruthy();
  });

  it('leaves out when they joined for someone who left', async () => {
    collaboration.getTopicPage.mockResolvedValueOnce(topicPage([post(1)], { authors: { [`${A}|u2`]: { postCount: 1, joinedAt: null } } }));
    show();
    const first = await screen.findByRole('article', { name: 'Post #1 by Bob' });
    expect(within(first).getByText('1 post')).toBeTruthy();
  });

  it("copies a post's link from its number", async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Copy link to post #3' }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(`${A}/channel/f1/post/p3`));
    expect(useUi.getState().toasts.map((t) => t.text)).toContain('Link copied');
  });

  it('quotes a post into the reply box', async () => {
    show();
    const third = await screen.findByRole('article', { name: 'Post #3 by Bob' });
    fireEvent.click(within(third).getByRole('button', { name: 'Quote' }));
    const box = screen.getByLabelText('Write a reply') as HTMLTextAreaElement;
    expect(box.value).toBe(quoteFor({ body: 'Body of 3', authorName: 'Bob', number: 3 }));
    expect(document.activeElement).toBe(box);
  });

  it('wraps the selection in ** with Bold', async () => {
    show();
    const box = await screen.findByLabelText('Write a reply') as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: 'say hello now' } });
    box.setSelectionRange(4, 9);
    fireEvent.click(screen.getByRole('button', { name: 'Bold' }));
    expect(box.value).toBe('say **hello** now');
  });

  it('wraps the selection in a spoiler tag', async () => {
    show();
    const box = await screen.findByLabelText('Write a reply') as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: 'the end' } });
    box.setSelectionRange(4, 7);
    fireEvent.click(screen.getByRole('button', { name: 'Spoiler' }));
    expect(box.value).toBe('the [spoiler]end[/spoiler]');
  });

  it('sends a reply as Markdown and moves to the last page', async () => {
    show();
    const box = await screen.findByLabelText('Write a reply');
    fireEvent.change(box, { target: { value: 'Agreed' } });
    fireEvent.click(screen.getByRole('button', { name: 'Post reply' }));
    await waitFor(() => expect(collaboration.reply).toHaveBeenCalledWith(T, 'Agreed', { markup: 'markdown' }));
    await waitFor(() => expect(collaboration.getTopicPage).toHaveBeenCalledWith(T, 3));
  });

  it('scrolls to your reply once it is posted', async () => {
    collaboration.getTopicPage.mockImplementation(async (_t: string, page: number) => (page === 3 ? topicPage([post(41)], { page, pageCount: 3 }) : topicPage([post(1), post(3)], { page, pageCount: 3 })));
    show();
    fireEvent.change(await screen.findByLabelText('Write a reply'), { target: { value: 'Agreed' } });
    fireEvent.click(screen.getByRole('button', { name: 'Post reply' }));
    const mine = await screen.findByRole('article', { name: 'Post #41 by Bob' });
    await waitFor(() => expect(scrolled).toContain(mine));
  });

  it('after a reply, opens the page the server says it is on (removed posts leave gaps)', async () => {
    collaboration.reply.mockResolvedValueOnce(post(22));
    collaboration.locatePost.mockResolvedValueOnce({ threadId: T, channelId: `${A}|f1`, postNumber: 22, page: 1 });
    show();
    fireEvent.change(await screen.findByLabelText('Write a reply'), { target: { value: 'Agreed' } });
    collaboration.getTopicPage.mockImplementation(async (_t: string, page: number) => topicPage(page === 1 ? [post(1), post(22)] : [], { page }));
    fireEvent.click(screen.getByRole('button', { name: 'Post reply' }));
    const mine = await screen.findByRole('article', { name: 'Post #22 by Bob' });
    await waitFor(() => expect(scrolled).toContain(mine));
    expect(collaboration.getTopicPage).not.toHaveBeenCalledWith(T, 2);
  });

  it('shows a removed post between the last page and this one', async () => {
    collaboration.getTopicPage.mockImplementation(async (_t: string, page: number) => topicPage([post(27)], { page, pageCount: 2, previousNumber: 25 }));
    show({ page: 2 });
    await screen.findByRole('article', { name: 'Post #27 by Bob' });
    expect(screen.getByText('Post #26 removed')).toBeTruthy();
    expect(screen.queryByText('Post #25 removed')).toBeNull();
  });

  it('shows the last page when asked for one past the end', async () => {
    collaboration.getTopicPage.mockImplementation(async (_t: string, page: number) => (page >= 3 ? topicPage([], { page, pageCount: 2 }) : topicPage([post(21)], { page, pageCount: 2 })));
    show({ page: 3 });
    expect(await screen.findByRole('article', { name: 'Post #21 by Bob' })).toBeTruthy();
  });

  it('tries marking read again when it failed', async () => {
    collaboration.markTopicRead.mockRejectedValueOnce(new Error('offline'));
    show();
    await waitFor(() => expect(collaboration.markTopicRead).toHaveBeenCalledTimes(2), { timeout: 4000 });
    expect(collaboration.markTopicRead).toHaveBeenLastCalledWith(T, 3);
  });

  it("marks the page read up to its highest post", async () => {
    show();
    await waitFor(() => expect(collaboration.markTopicRead).toHaveBeenCalledWith(T, 3));
    expect(collaboration.markTopicRead).toHaveBeenCalledTimes(1);
  });

  it('scrolls to the post it was opened at', async () => {
    show({ focusPost: 3 });
    const third = await screen.findByRole('article', { name: 'Post #3 by Bob' });
    await waitFor(() => expect(scrolled).toContain(third));
  });

  it('pages at the top and the bottom', async () => {
    collaboration.getTopicPage.mockImplementation(async (_t: string, page: number) => topicPage([post(page * 20 - 19)], { page, pageCount: 3, total: 60 }));
    show();
    await screen.findByText('Body of 1');
    expect(screen.getAllByRole('navigation', { name: 'Pages' })).toHaveLength(2);
    fireEvent.click(screen.getAllByRole('button', { name: 'Page 2' })[0]!);
    expect(await screen.findByText('Body of 21')).toBeTruthy();
  });

  it('tells members a locked topic is closed, with no reply box', async () => {
    collaboration.getTopicPage.mockResolvedValueOnce(topicPage([post(1)], { thread: thread({ locked: true }) }));
    show();
    expect(await screen.findByText('Moderators locked this topic. Replies are closed.')).toBeTruthy();
    expect(screen.queryByLabelText('Write a reply')).toBeNull();
  });

  it('reveals a spoiler on click', async () => {
    collaboration.getTopicPage.mockResolvedValueOnce(topicPage([post(1, { body: 'It was [spoiler]the butler[/spoiler]' })]));
    show();
    const spoiler = await screen.findByText('the butler');
    expect(spoiler.className).toContain('mu-spoiler');
    fireEvent.click(spoiler);
    expect(spoiler.className).toContain('mu-spoiler-shown');
  });

  it('goes back to the topic list from the breadcrumb', async () => {
    show();
    await screen.findByText('Body of 1');
    fireEvent.click(within(screen.getByRole('navigation', { name: 'Breadcrumb' })).getByRole('button', { name: 'guides' }));
    expect(onBack).toHaveBeenCalled();
  });
});
