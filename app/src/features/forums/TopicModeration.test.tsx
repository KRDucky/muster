import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, Community, ForumPost, ForumThread, User } from '@/types/models';

const A = 'https://a.example';
const ME = `${A}|u1`;
const people: User[] = [
  { id: ME, handle: 'alice', instanceHost: 'a.example', displayName: 'Alice', presence: 'online', activity: null },
  { id: `${A}|u2`, handle: 'bob', instanceHost: 'a.example', displayName: 'Bob', presence: 'online', activity: null },
];
let role: Community['myRole'] = 'Member';
const thread = (extra: Partial<ForumThread> = {}): ForumThread => ({ id: `${A}|t1`, channelId: `${A}|f1`, title: 'Loadouts', tags: ['Guide'], authorId: `${A}|u2`, replyCount: 0, lastActivityAt: '2026-12-11T10:00:00Z', pinned: false, locked: false, ...extra });
const pageOf = (t: ForumThread, posts: ForumPost[]) => ({ thread: t, posts, authors: {}, page: 1, pageCount: 1, total: posts.length });
const collaboration = {
  listTopics: vi.fn(async () => ({ items: [{ ...thread(), preview: 'Opening', lastPostNumber: 1, lastPosterId: `${A}|u2`, recentRepliers: [], replierCount: 0, unread: false, firstUnreadNumber: null }], tags: ['Guide'], page: 1, pageCount: 1, total: 1 })),
  getTopicPage: vi.fn(async () => pageOf(thread(), [{ id: `${A}|t1`, threadId: `${A}|t1`, number: 1, authorId: `${A}|u2`, body: 'Opening', markup: 'markdown', createdAt: '2026-12-11T10:00:00Z', editedAt: null, replyToId: null }])),
  markTopicRead: vi.fn(async () => undefined),
  reply: vi.fn(), createThread: vi.fn(), updateThread: vi.fn(async () => thread()), deleteThread: vi.fn(async () => undefined),
};
const markRead = vi.fn(async () => undefined);
vi.mock('@/services/container', () => ({
  services: () => ({
    collaboration,
    identity: { me: async () => people[0], getUsers: async (ids: string[]) => people.filter((u) => ids.includes(u.id)) },
    communities: { listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: role }], getGroups: async () => [], markRead },
    files: { listEmotes: async () => [], emoteImage: async () => new Blob() },
    servers: { capabilities: async () => ({ features: ['forums'] }) },
  }),
}));
const actions = { openChannel: vi.fn(), openModule: vi.fn(), openForumBoard: vi.fn() };
vi.mock('@/features/workspaces/actions', () => actions);
const { TopicList } = await import('./TopicList');

const channel = { id: `${A}|f1`, name: 'guides', type: 'forum', communityId: `${A}|k1` } as Channel;
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><TopicList channel={channel} /></Tooltip.Provider></QueryClientProvider>);

beforeEach(() => { vi.clearAllMocks(); role = 'Member'; vi.spyOn(window, 'confirm').mockReturnValue(true); });

/** Moderating a topic opened from the topic list (pin, lock, edit, delete, locked replies). */
describe('forum topics', () => {
  it('names the last poster on the card', async () => {
    show();
    expect(await screen.findByText(/Bob ·/)).toBeTruthy();
  });

  it("lets a member only reply to someone else's topic", async () => {
    show();
    fireEvent.click(await screen.findByText('Loadouts'));
    await screen.findByText('Opening');
    expect(screen.queryByRole('button', { name: 'Delete topic' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Pin topic' })).toBeNull();
  });

  it('lets the owner pin, lock and delete; deleting goes back to the list', async () => {
    role = 'Owner';
    show();
    fireEvent.click(await screen.findByText('Loadouts'));
    fireEvent.click(await screen.findByRole('button', { name: 'Pin topic' }));
    await waitFor(() => expect(collaboration.updateThread).toHaveBeenCalledWith(`${A}|t1`, { pinned: true }));
    fireEvent.click(screen.getByRole('button', { name: 'Lock topic' }));
    await waitFor(() => expect(collaboration.updateThread).toHaveBeenCalledWith(`${A}|t1`, { locked: true }));
    fireEvent.click(screen.getByRole('button', { name: 'Delete topic' }));
    await waitFor(() => expect(collaboration.deleteThread).toHaveBeenCalledWith(`${A}|t1`));
    expect(await screen.findByRole('button', { name: 'New topic' })).toBeTruthy();
  });

  it('lets the author edit the title and tags', async () => {
    collaboration.getTopicPage.mockResolvedValueOnce(pageOf(thread({ authorId: ME }), []));
    show();
    fireEvent.click(await screen.findByText('Loadouts'));
    fireEvent.click(await screen.findByRole('button', { name: 'Edit topic' }));
    fireEvent.change(screen.getByLabelText('Topic title'), { target: { value: 'C2 loadouts' } });
    fireEvent.change(screen.getByLabelText('Topic tags, comma separated'), { target: { value: 'Guide, C2' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(collaboration.updateThread).toHaveBeenCalledWith(`${A}|t1`, { title: 'C2 loadouts', tags: ['Guide', 'C2'] }));
  });

  it('gives moderators the reply box in a locked topic, with a note', async () => {
    role = 'Owner';
    collaboration.getTopicPage.mockResolvedValueOnce(pageOf(thread({ locked: true }), []));
    show();
    fireEvent.click(await screen.findByText('Loadouts'));
    expect(await screen.findByLabelText('Write a reply')).toBeTruthy();
    expect(screen.getByText(/Locked: only moderators can reply/)).toBeTruthy();
  });

  it('gives members no reply box in a locked topic', async () => {
    collaboration.getTopicPage.mockResolvedValueOnce(pageOf(thread({ locked: true }), []));
    show();
    fireEvent.click(await screen.findByText('Loadouts'));
    expect(await screen.findByText(/Replies are closed/)).toBeTruthy();
    expect(screen.queryByLabelText('Write a reply')).toBeNull();
  });

  it('keeps an open title edit when the topic is pinned', async () => {
    role = 'Owner';
    show();
    fireEvent.click(await screen.findByText('Loadouts'));
    fireEvent.click(await screen.findByRole('button', { name: 'Edit topic' }));
    fireEvent.change(screen.getByLabelText('Topic title'), { target: { value: 'Half typed' } });
    fireEvent.click(screen.getByRole('button', { name: 'Pin topic' }));
    await waitFor(() => expect(collaboration.updateThread).toHaveBeenCalledWith(`${A}|t1`, { pinned: true }));
    await waitFor(() => expect(collaboration.getTopicPage).toHaveBeenCalledTimes(2));
    expect((screen.getByLabelText('Topic title') as HTMLInputElement).value).toBe('Half typed');
  });

  it('offers a way back when the topic is gone', async () => {
    collaboration.getTopicPage.mockRejectedValueOnce(new Error('Not found'));
    show();
    fireEvent.click(await screen.findByText('Loadouts'));
    expect(await screen.findByText('Could not load this')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'guides' }));
    expect(await screen.findByRole('button', { name: 'New topic' })).toBeTruthy();
  });
});
