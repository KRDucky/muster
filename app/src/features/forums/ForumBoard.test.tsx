import { fireEvent, render, screen, within } from '@testing-library/react';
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
const sum = (c: Channel, extra: Partial<ForumSummary> = {}): ForumSummary =>
  ({ channelId: c.id, archived: c.archived, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null, ...extra });
const people: User[] = [{ id: `${A}|u1`, handle: 'alice', instanceHost: 'a.example', displayName: 'Alice', presence: 'online', activity: null }];

vi.mock('@/services/container', () => ({
  services: () => ({
    communities: { getGroups: async () => groups, getChannels: async () => channels, getMyPermissions: async () => [] },
    collaboration: { getForumSummaries: async () => summaries },
    identity: { getUsers: async (ids: string[]) => people.filter((u) => ids.includes(u.id)) },
  }),
}));
const actions = { openChannel: vi.fn(), openModule: vi.fn() };
vi.mock('@/features/workspaces/actions', () => actions);
const { ForumBoard, buildBoard } = await import('./ForumBoard');

const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><ForumBoard communityId={K} /></Tooltip.Provider></QueryClientProvider>);

beforeEach(() => {
  vi.clearAllMocks();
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
  it('keeps area and section order, puts other forums last, and keeps only forum channels it can see', () => {
    const board = buildBoard(groups, channels, summaries);
    expect(board.map((a) => [a.name, a.sections.map((s) => [s.name, s.forums.map((f) => f.channel.name)])])).toEqual([
      ['Community', [['Strategy', ['fleet-ops', 'trade-routes']], ['Other forums', ['misc']]]],
      ['Squads', [['Ops', ['old']]]],
    ]);
  });

  it('gives a forum without a summary zero counts instead of dropping it', () => {
    const misc0 = buildBoard(groups, channels, summaries)[0]!.sections[1]!.forums[0]!;
    expect(misc0.summary).toEqual({ channelId: misc.id, archived: false, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null });
  });
});

describe('ForumBoard', () => {
  it('shows areas, sections and each sub-forum with its counts and latest thread', async () => {
    show();
    expect(await screen.findByRole('heading', { name: 'Community' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Squads' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Strategy' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Other forums' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: 'Arma' })).toBeNull();
    const row = screen.getByRole('article', { name: 'fleet-ops' });
    expect(row.textContent).toContain('Planning ops');
    expect(row.textContent).toContain('2 threads · 4 posts');
    expect(row.textContent).toContain('Loadouts');
    expect(await within(row).findByText(/Alice/)).toBeTruthy();
    expect(screen.getByRole('article', { name: 'trade-routes' }).textContent).toContain('1 thread · 1 post');
    expect(screen.getByRole('article', { name: 'trade-routes' }).textContent).toContain('Deleted account');
    expect(screen.getByRole('article', { name: 'old' }).textContent).toContain('Archived');
    expect(screen.getByRole('article', { name: 'misc' }).textContent).toContain('No threads yet');
    expect(screen.queryByRole('article', { name: 'general' })).toBeNull();
  });

  it('opens a sub-forum', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Open fleet-ops' }));
    expect(actions.openChannel).toHaveBeenCalledWith(fleet.id);
  });

  it('says when there are no forums yet', async () => {
    channels = [chat];
    summaries = [];
    show();
    expect(await screen.findByText('No forums yet')).toBeTruthy();
  });
});
