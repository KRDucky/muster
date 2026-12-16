import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, ForumSummary, GameGroup, User } from '@/types/models';

const A = 'https://a.example';
const K = `${A}|k1`;
const WIDE = `${K}#community`;
const ch = (id: string, name: string, type: Channel['type'] = 'forum', extra: Partial<Channel> = {}) =>
  ({ id: `${A}|${id}`, name, type, topic: '', communityId: K, groupId: null, categoryId: null, archived: false, ...extra }) as Channel;
const fleet = ch('f1', 'fleet-ops', 'forum', { topic: 'Planning ops' });
const orphanAuthor = ch('f6', 'trade-routes');
const chat = ch('t1', 'general', 'text');
const misc = ch('f3', 'misc');
const old = ch('f4', 'old', 'forum', { archived: true });
const unseen = ch('f9', 'hidden');
let groups: GameGroup[] = [];
let channels: Channel[] = [];
let summaries: ForumSummary[] = [];
let newest: string | null = null;
const markForumAreaRead = vi.fn(async (_c: string, _g: string | null) => undefined);
const sum = (c: Channel, extra: Partial<ForumSummary> = {}): ForumSummary =>
  ({ channelId: c.id, archived: c.archived, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null, unread: false, ...extra });
let perms: string[] = [];
const communities = {
  getGroups: vi.fn(async () => groups), getChannels: vi.fn(async () => channels), getMyPermissions: vi.fn(async () => perms),
  listMyCommunities: vi.fn(async (): Promise<unknown[]> => [{ id: K, name: 'Wing', instanceId: A, myRole: 'Owner' }]),
  updateChannel: vi.fn(async (_c: string, _id: string, _p: unknown) => ({})), moveCategory: vi.fn(async (_c: string, _id: string, _p: number) => undefined), createCategory: vi.fn(), createChannel: vi.fn(),
};
const people: User[] = [{ id: `${A}|u1`, handle: 'alice', instanceHost: 'a.example', displayName: 'Alice', presence: 'online', activity: null }];

vi.mock('@/services/container', () => ({
  services: () => ({
    communities,
    servers: { capabilities: async () => undefined },
    collaboration: { getForumSummaries: async () => ({ forums: summaries, newestMemberId: newest }), markForumAreaRead },
    identity: { getUsers: async (ids: string[]) => people.filter((u) => ids.includes(u.id)) },
  }),
}));
const actions = { openChannel: vi.fn(), openModule: vi.fn() };
vi.mock('@/features/workspaces/actions', () => actions);
const { ForumBoard, buildBoard } = await import('./ForumBoard');

let client = new QueryClient();
const G1 = `${A}|g1`;
const show = (groupId = WIDE) => render(<QueryClientProvider client={client}><Tooltip.Provider><ForumBoard communityId={K} groupId={groupId} /></Tooltip.Provider></QueryClientProvider>);

beforeEach(() => {
  vi.clearAllMocks();
  perms = [];
  newest = null;
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  groups = [
    { id: WIDE, communityId: K, name: 'Community', game: null, categories: [
      { id: `${A}|cat1`, name: 'Strategy', channelIds: [fleet.id, chat.id, orphanAuthor.id, unseen.id] },
      { id: `${WIDE}#uncategorized`, name: 'Channels', channelIds: [misc.id] },
    ] },
    { id: `${A}|g1`, communityId: K, name: 'Squads', game: 'Star Citizen', categories: [
      { id: `${A}|cat2`, name: 'Ops', channelIds: [old.id] },
      { id: `${A}|cat3`, name: 'Chatter', channelIds: [chat.id] },
    ] },
    { id: `${A}|g2`, communityId: K, name: 'Arma', game: 'Arma 3', categories: [{ id: `${A}|cat4`, name: 'Talk', channelIds: [] }] },
  ];
  channels = [fleet, chat, orphanAuthor, misc, old];
  summaries = [
    sum(fleet, { threadCount: 2, postCount: 4, lastActivityAt: '2026-12-12T10:00:00Z', latestThread: { id: `${A}|th1`, title: 'Loadouts', authorId: `${A}|u1`, lastActivityAt: '2026-12-12T10:00:00Z' } }),
    sum(orphanAuthor, { threadCount: 1, postCount: 1, lastActivityAt: '2026-12-11T10:00:00Z', latestThread: { id: `${A}|th2`, title: 'Old route', authorId: null, lastActivityAt: '2026-12-11T10:00:00Z' } }),
    sum(old),
  ];
});

describe('buildBoard', () => {
  it("keeps one area's sections in order, other forums last, and only forum channels it can see", () => {
    const names = (id: string) => buildBoard(groups, channels, summaries, id).map((s) => [s.name, s.forums.map((f) => f.channel.name)]);
    expect(names(WIDE)).toEqual([['Strategy', ['fleet-ops', 'trade-routes']], ['Other forums', ['misc']]]);
    expect(names(G1)).toEqual([['Ops', ['old']]]);
    expect(names(`${A}|g2`)).toEqual([]);
  });

  it('keeps empty sections while arranging the board', () => {
    expect(buildBoard(groups, channels, summaries, `${A}|g2`, true).map((s) => s.name)).toEqual(['Talk']);
  });

  it('gives a forum without a summary zero counts instead of dropping it', () => {
    const misc0 = buildBoard(groups, channels, summaries, WIDE)[1]!.forums[0]!;
    expect(misc0.summary).toEqual({ channelId: misc.id, archived: false, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null, unread: false });
  });
});

describe('ForumBoard', () => {
  it("shows one area's sections, each forum with its counts and latest topic", async () => {
    show();
    expect(await screen.findByRole('heading', { name: 'Forum' })).toBeTruthy();
    expect(await screen.findByRole('heading', { name: 'Strategy' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Other forums' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: 'Ops' })).toBeNull();
    expect(screen.queryByRole('article', { name: 'old' })).toBeNull();
    const row = screen.getByRole('article', { name: 'fleet-ops' });
    expect(row.textContent).toContain('Planning ops');
    expect(row.textContent).toContain('2 topics');
    expect(row.textContent).toContain('4 posts');
    expect(row.textContent).toContain('Loadouts');
    expect(await within(row).findByText(/Alice/)).toBeTruthy();
    expect(screen.getByRole('article', { name: 'trade-routes' }).textContent).toContain('1 topic');
    expect(screen.getByRole('article', { name: 'trade-routes' }).textContent).toContain('Deleted account');
    expect(screen.getByRole('article', { name: 'misc' }).textContent).toContain('No topics yet');
    expect(screen.queryByRole('article', { name: 'general' })).toBeNull();
  });

  it("a game group's board shows its own forums under its name", async () => {
    show(G1);
    expect(await screen.findByRole('heading', { name: 'Squads · Forum' })).toBeTruthy();
    expect((await screen.findByRole('article', { name: 'old' })).textContent).toContain('Archived');
    expect(screen.queryByRole('article', { name: 'fleet-ops' })).toBeNull();
  });

  it('heads the sections with Topics, Posts and Last post', async () => {
    show();
    const bar = await screen.findByRole('heading', { name: 'Strategy' });
    expect(bar.parentElement?.textContent).toContain('Topics');
    expect(bar.parentElement?.textContent).toContain('Posts');
    expect(bar.parentElement?.textContent).toContain('Last post');
  });

  it("marks a forum with unread topics, and sums the area's topics and posts with the newest member", async () => {
    summaries[0] = { ...summaries[0]!, unread: true };
    newest = `${A}|u1`;
    show();
    const row = await screen.findByRole('article', { name: 'fleet-ops' });
    expect(within(row).getByText('New posts')).toBeTruthy();
    expect(within(screen.getByRole('article', { name: 'trade-routes' })).queryByText('New posts')).toBeNull();
    await waitFor(() => expect(screen.getByRole('contentinfo').textContent).toBe('3 topics · 5 posts · Newest member: Alice'));
  });

  it('marks the whole area read: the community-wide forums as null, a game group by its id', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Mark all read' }));
    await waitFor(() => expect(markForumAreaRead).toHaveBeenCalledWith(K, null));
    client.clear();
    show(G1);
    fireEvent.click((await screen.findAllByRole('button', { name: 'Mark all read' })).at(-1)!);
    await waitFor(() => expect(markForumAreaRead).toHaveBeenCalledWith(K, G1));
  });

  it('opens a sub-forum', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Open fleet-ops' }));
    expect(actions.openChannel).toHaveBeenCalledWith(fleet.id);
  });

  it('says when there are no forums yet', async () => {
    show(`${A}|g2`);
    expect(await screen.findByText('No forums yet')).toBeTruthy();
  });
});

describe('managing the board', () => {
  const manage = async (groupId = WIDE) => {
    perms = ['channels.manage'];
    show(groupId);
    fireEvent.click(await screen.findByRole('button', { name: 'Manage forums' }));
  };

  it('is offered only to members who may manage channels', async () => {
    show();
    await screen.findByRole('heading', { name: 'Strategy' });
    expect(screen.queryByRole('button', { name: 'Manage forums' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Move fleet-ops down' })).toBeNull();
  });

  it('adds a section to the area and a sub-forum to a section, preselected', async () => {
    await manage();
    fireEvent.click(screen.getByRole('button', { name: 'New section' }));
    const sectionDialog = await screen.findByRole('dialog', { name: 'New category' });
    expect((within(sectionDialog).getByLabelText('Place') as HTMLSelectElement).value).toBe(WIDE);
    fireEvent.click(within(sectionDialog).getByRole('button', { name: 'Cancel' }));
    fireEvent.click(screen.getByRole('button', { name: 'New sub-forum in Strategy' }));
    const forumDialog = await screen.findByRole('dialog', { name: 'New channel' });
    expect((within(forumDialog).getByLabelText('Type') as HTMLSelectElement).value).toBe('forum');
    expect((within(forumDialog).getByLabelText('Place') as HTMLSelectElement).value).toBe(WIDE);
    expect((within(forumDialog).getByLabelText('Category') as HTMLSelectElement).value).toBe(`${A}|cat1`);
  });

  it('offers no move past either end', async () => {
    await manage();
    expect(screen.queryByRole('button', { name: 'Move fleet-ops up' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Move fleet-ops down' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Move trade-routes up' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Move trade-routes down' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Move Strategy up' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Move Other forums up' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Edit Other forums' })).toBeNull();
  });

  it("moves a sub-forum up, renumbering its section's channels and keeping the others' order", async () => {
    await manage();
    const spy = vi.spyOn(client, 'invalidateQueries');
    fireEvent.click(screen.getByRole('button', { name: 'Move trade-routes up' }));
    // Section order is fleet-ops, general, trade-routes, hidden: trade-routes goes where fleet-ops was.
    await waitFor(() => expect(communities.updateChannel).toHaveBeenCalledTimes(3));
    expect(communities.updateChannel.mock.calls.map((c) => [c[1], c[2]])).toEqual([
      [orphanAuthor.id, { position: 0 }], [fleet.id, { position: 1 }], [chat.id, { position: 2 }],
    ]);
    await waitFor(() => expect(spy.mock.calls.map(([f]) => JSON.stringify(f?.queryKey))).toEqual(expect.arrayContaining(['["groups"]', '["channels"]', '["forumSummaries"]'])));
  });

  it("moves a section among its area's categories", async () => {
    groups[1]!.categories = [{ id: `${A}|cat2`, name: 'Ops', channelIds: [old.id] }, { id: `${A}|cat5`, name: 'Logistics', channelIds: [misc.id] }];
    groups[0]!.categories = groups[0]!.categories.filter((c) => c.id === `${A}|cat1`);
    await manage(G1);
    fireEvent.click(screen.getByRole('button', { name: 'Move Logistics up' }));
    await waitFor(() => expect(communities.moveCategory).toHaveBeenCalledTimes(2));
    expect(communities.moveCategory.mock.calls.map((c) => [c[1], c[2]])).toEqual([[`${A}|cat5`, 0], [`${A}|cat2`, 1]]);
  });

  it("shows the server's refusal", async () => {
    await manage();
    communities.updateChannel.mockRejectedValueOnce(Object.assign(new Error('You may not manage channels here'), { code: 'forbidden' }));
    fireEvent.click(screen.getByRole('button', { name: 'Move fleet-ops down' }));
    expect((await screen.findByRole('alert')).textContent).toContain('You may not manage channels here');
  });

  it('opens the settings of a section or a sub-forum', async () => {
    await manage();
    fireEvent.click(screen.getByRole('button', { name: 'Edit fleet-ops' }));
    expect(await screen.findByRole('dialog')).toBeTruthy();
    expect((screen.getByLabelText('Topic') as HTMLInputElement).value).toBe('Planning ops');
  });

  it('shows sections without forums while managing, so a first sub-forum can be added', async () => {
    await manage(`${A}|g2`);
    expect(await screen.findByRole('heading', { name: 'Talk' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'New sub-forum in Talk' }));
    const dialog = await screen.findByRole('dialog', { name: 'New channel' });
    expect((within(dialog).getByLabelText('Category') as HTMLSelectElement).value).toBe(`${A}|cat4`);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    fireEvent.click(screen.getByRole('button', { name: 'Manage forums' }));
    expect(screen.queryByRole('heading', { name: 'Talk' })).toBeNull();
  });

  it('keeps the move buttons off until the board has the new order', async () => {
    await manage();
    let settle = () => {};
    vi.spyOn(client, 'invalidateQueries').mockImplementation(() => new Promise<void>((r) => { settle = r; }));
    fireEvent.click(screen.getByRole('button', { name: 'Move trade-routes up' }));
    await waitFor(() => expect(communities.updateChannel).toHaveBeenCalledTimes(3));
    await new Promise((r) => setTimeout(r, 20));
    expect((screen.getByRole('button', { name: 'Move fleet-ops down' }) as HTMLButtonElement).disabled).toBe(true);
    settle();
  });

  it('marks a forum archived as soon as the channel list says so', async () => {
    channels = channels.map((c) => (c.id === fleet.id ? { ...c, archived: true } : c));
    show();
    expect((await screen.findByRole('article', { name: 'fleet-ops' })).textContent).toContain('Archived');
  });

  it('keeps New section and New sub-forum off until the community has loaded', async () => {
    communities.listMyCommunities.mockImplementationOnce(() => new Promise(() => undefined));
    await manage();
    expect((screen.getByRole('button', { name: 'New section' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'New sub-forum in Strategy' }) as HTMLButtonElement).disabled).toBe(true);
  });
});
