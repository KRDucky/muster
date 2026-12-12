import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const A = 'https://a.example';
const fail = { notes: false, mark: false };
const listed = { n: 0 };
const data = { dms: [] as object[], events: [] as object[], notes: [] as object[], tasks: [] as object[], channels: [] as object[], live: [] as object[] | Error };
const calendarCalls: { from: string; to: string }[] = [];
const openModule = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openModule: (...a: unknown[]) => openModule(...a), openChannel: vi.fn() }));
vi.mock('@/services/container', () => ({
  services: () => ({
    communities: { listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', instanceId: A }], getChannels: async () => data.channels, listDirectChannels: async () => data.dms },
    calendar: { listEvents: async (range: { from: string; to: string }) => { calendarCalls.push(range); return data.events; } },
    streaming: { listLive: async () => { if (data.live instanceof Error) throw data.live; return data.live; } },
    notifications: { list: async () => { listed.n++; if (fail.notes) throw new Error('down'); return data.notes; }, markRead: async () => { if (fail.mark) throw new Error('down'); } },
    collaboration: { listTasks: async () => data.tasks },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { HomeOverviewPanel } = await import('./HomeOverview');
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><HomeOverviewPanel /></QueryClientProvider>);
const HEADINGS = ['Unread', 'Upcoming', 'Invitations', 'Announcements', 'Activity', 'My tasks'];

beforeEach(() => { fail.notes = false; fail.mark = false; data.dms = []; data.events = []; data.notes = []; data.tasks = []; data.channels = []; data.live = []; calendarCalls.length = 0; openModule.mockClear(); });

describe('Home overview', () => {
  it('shows only sections that have something', async () => {
    data.dms = [{ id: `${A}|d1`, name: 'Bob', type: 'dm', unreadCount: 2, mentionCount: 0 }];
    data.events = [{ id: `${A}|e1`, title: 'Squad night', occurrenceStart: new Date(Date.now() + 864e5).toISOString(), communityId: `${A}|k1`, goingCount: 1, participantLimit: null, myRsvp: null }];
    data.tasks = [{ id: `${A}|t1`, channelId: null, title: 'Pack gear', done: false, due: null, priority: 'medium', assigneeId: null, creatorId: null }];
    show();
    expect(await screen.findByRole('region', { name: 'Unread' })).toBeTruthy();
    expect(await screen.findByRole('region', { name: 'My tasks' })).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Upcoming' })).toBeTruthy();
    expect(screen.getByText('Bob')).toBeTruthy();
    for (const h of ['Invitations', 'Announcements', 'Activity']) expect(screen.queryByRole('region', { name: h })).toBeNull();
    expect(screen.queryByText('All caught up')).toBeNull();
  });

  it("shows who's live, and opens a stream to watch it", async () => {
    data.live = [{ id: `${A}|s1`, title: 'Night ops', game: 'Arma', provider: 'p2p', viewerCount: 4, communityId: `${A}|k1`, channelId: null }];
    show();
    const region = await screen.findByRole('region', { name: 'Live now' });
    fireEvent.click(within(region).getByRole('button', { name: /Night ops/ }));
    expect(openModule).toHaveBeenCalledWith('stream-player');
  });

  it("a server that can't list streams leaves the section out, not the overview", async () => {
    data.live = new Error('not available');
    show();
    expect(await screen.findByText('All caught up')).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Live now' })).toBeNull();
  });

  it('the upcoming window moves on as time passes', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      show();
      await waitFor(() => expect(calendarCalls.length).toBeGreaterThan(0));
      const first = calendarCalls[0]!.from;
      await act(async () => { vi.advanceTimersByTime(2 * 3600_000); });
      await waitFor(() => expect(calendarCalls.some((c) => c.from > first)).toBe(true));
    } finally { vi.useRealTimers(); }
  });

  it('says All caught up when everything is empty', async () => {
    data.tasks = [{ id: `${A}|t2`, channelId: null, title: 'Done already', done: true, due: null, priority: 'low', assigneeId: null, creatorId: null }];
    show();
    expect(await screen.findByText('All caught up')).toBeTruthy();
    await waitFor(() => expect(screen.getAllByText('All caught up')).toHaveLength(1));
    for (const h of HEADINGS) expect(screen.queryByRole('region', { name: h })).toBeNull();
  });
});

describe('Home overview when a source fails', () => {
  it('does not claim All caught up when something could not load', async () => {
    fail.notes = true;
    show();
    expect(await screen.findByText("Some of your overview couldn't load")).toBeTruthy();
    expect(screen.queryByText('All caught up')).toBeNull();
  });
});

describe('Home overview notifications', () => {
  it('a clicked notification is refetched so it leaves the overview', async () => {
    data.notes = [{ id: `${A}|n1`, kind: 'announcement', title: 'Patch night', body: '', read: false, createdAt: '2026-12-12T00:00:00Z', target: {} }];
    show();
    fireEvent.click(await screen.findByText('Patch night'));
    const before = listed.n;
    await waitFor(() => expect(listed.n).toBeGreaterThan(before));
  });
});

describe('Home overview notification kinds', () => {
  it('notifications of kinds it does not list leave it All caught up', async () => {
    data.notes = [{ id: `${A}|n2`, kind: 'mention', title: 'Bob mentioned you', body: '', read: false, createdAt: '2026-12-12T00:00:00Z', target: {} }];
    show();
    expect(await screen.findByText('All caught up')).toBeTruthy();
  });

  it('a failed mark-as-read still refreshes and does not throw', async () => {
    fail.mark = true;
    data.notes = [{ id: `${A}|n3`, kind: 'announcement', title: 'Patch night', body: '', read: false, createdAt: '2026-12-12T00:00:00Z', target: {} }];
    show();
    fireEvent.click(await screen.findByText('Patch night'));
    const before = listed.n;
    await waitFor(() => expect(listed.n).toBeGreaterThan(before));
  });
});
