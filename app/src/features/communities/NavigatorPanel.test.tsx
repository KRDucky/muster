import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, Community, GameGroup } from '@/types/models';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';

const S = 'https://a.example';
const COMMUNITY = `${S}|k1`;
let role: Community['myRole'] = 'Owner';
const markRead = vi.fn(async () => undefined);
const deleteChannel = vi.fn(async () => undefined);
const getGroups = vi.fn(async () => groups);
const channel = (id: string, name: string, extra: Partial<Channel> = {}) =>
  ({ id: `${S}|${id}`, communityId: COMMUNITY, name, type: 'text', unreadCount: 0, mentionCount: 0, archived: false, ...extra } as Channel);
const channels = [channel('c1', 'general', { unreadCount: 3 }), channel('c2', 'ops'), channel('c3', 'sc-chat', { groupId: `${S}|g1` }), channel('f1', 'fleet-ops', { type: 'forum' })];
let forumUnread = false;
const base = { id: `${COMMUNITY}#community`, communityId: COMMUNITY, name: 'Community', game: null, categories: [{ id: `${S}|cat1`, name: 'Text', channelIds: [`${S}|c1`, `${S}|c2`, `${S}|f1`] }] } as unknown as GameGroup;
const starCitizen = { id: `${S}|g1`, communityId: COMMUNITY, name: 'Star Citizen', game: 'Star Citizen', categories: [{ id: `${S}|cat2`, name: 'Ships', channelIds: [`${S}|c3`] }] } as unknown as GameGroup;
let groups: GameGroup[] = [base];
const media = { on: false };
const narrow = (on: boolean) => { media.on = on; vi.stubGlobal('matchMedia', (q: string) => ({ get matches() { return media.on; }, media: q, addEventListener: () => undefined, removeEventListener: () => undefined })); };

vi.mock('@/services/container', () => ({
  services: () => ({
    communities: {
      listMyCommunities: async () => [{ id: COMMUNITY, instanceId: S, name: 'Weekend Wing', myRole: role } as Community],
      listInstances: async () => [{ id: S, host: 'a.example', latencyMs: null }],
      getGroups: () => getGroups(),
      getChannels: async () => channels,
      markRead, deleteChannel,
    },
    servers: { state: () => 'authenticated', capabilities: async () => null },
    collaboration: { getForumSummaries: async () => ({ forums: [{ channelId: `${S}|f1`, archived: false, threadCount: 1, postCount: 1, lastActivityAt: null, latestThread: null, unread: forumUnread }], newestMemberId: null }) },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const openChannel = vi.fn();
const openForumBoard = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openChannel: (...a: unknown[]) => openChannel(...a), openForumBoard: (...a: unknown[]) => openForumBoard(...a), openModule: vi.fn() }));
const { NavigatorPanel } = await import('./CommunityPanels');
const { useUi } = await import('@/stores/uiStore');
const { useSettings } = await import('@/stores/settingsStore');
const { useShell } = await import('@/stores/shellStore');

const show = async () => {
  render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><NavigatorPanel {...({} as IDockviewPanelProps<ModuleParams>)} /></Tooltip.Provider></QueryClientProvider>);
  return screen.findByRole('button', { name: /^Text general$/ });
};
const rightClick = async (name: RegExp) => {
  fireEvent.contextMenu(await screen.findByRole('button', { name }));
  return screen.findByRole('menu');
};

beforeEach(() => {
  role = 'Owner';
  groups = [base];
  narrow(false);
  useShell.setState({ lastGroup: {} });
  markRead.mockClear(); deleteChannel.mockClear(); getGroups.mockClear(); openForumBoard.mockClear();
  forumUnread = false;
  useUi.getState().set({ activeCommunityId: COMMUNITY });
  useSettings.getState().set({ mutedChannels: {} });
});

describe('channel list rows', () => {
  it('right-clicking a channel offers mark as read, mute and copy link, then settings and delete for owners', async () => {
    await show();
    const menu = await rightClick(/^Text general$/);
    expect(within(menu).getAllByRole('menuitem').map((i) => i.textContent)).toEqual(['Mark as read', 'Mute channel', 'Copy link', 'Channel settings', 'Delete channel']);
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Mark as read' }));
    await waitFor(() => expect(markRead).toHaveBeenCalledWith(`${S}|c1`));
  });

  it('members get the menu without settings or delete', async () => {
    role = 'Member';
    await show();
    const menu = await rightClick(/^Text general$/);
    expect(within(menu).getAllByRole('menuitem').map((i) => i.textContent)).toEqual(['Mark as read', 'Mute channel', 'Copy link']);
  });

  it('muting is kept on this device and hides the unread count', async () => {
    await show();
    expect(screen.getByText('3')).toBeTruthy();
    fireEvent.click(within(await rightClick(/^Text general$/)).getByRole('menuitem', { name: 'Mute channel' }));
    expect(useSettings.getState().mutedChannels).toEqual({ [`${S}|c1`]: true });
    await waitFor(() => expect(screen.queryByText('3')).toBeNull());
    expect(within(await rightClick(/^Text general$/)).getByRole('menuitem', { name: 'Unmute channel' })).toBeTruthy();
  });

  it('copy link puts the channel link on the clipboard', async () => {
    const writeText = vi.fn(async () => undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    await show();
    fireEvent.click(within(await rightClick(/^Text general$/)).getByRole('menuitem', { name: 'Copy link' }));
    expect(writeText).toHaveBeenCalledWith(`${S}/channel/c1`);
  });

  it('delete asks first, then deletes the channel', async () => {
    await show();
    fireEvent.click(within(await rightClick(/^Text ops$/)).getByRole('menuitem', { name: 'Delete channel' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(within(dialog).getByText(/Delete #ops\?/)).toBeTruthy();
    await act(async () => { fireEvent.click(within(dialog).getByRole('button', { name: 'Delete channel' })); });
    await waitFor(() => expect(deleteChannel).toHaveBeenCalledWith(COMMUNITY, `${S}|c2`));
  });

  it('row actions are hover icons, not always-visible "more" buttons', async () => {
    await show();
    const row = screen.getByRole('button', { name: /^Text general$/ }).closest('.mu-row')!;
    const actions = row.querySelector('.mu-row-actions');
    expect(actions).not.toBeNull();
    expect(within(actions as HTMLElement).getByRole('button', { name: 'Mute general' })).toBeTruthy();
    expect(within(actions as HTMLElement).getByRole('button', { name: 'Channel settings for general' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /^More/ })).toBeNull();
  });
});

describe('game groups', () => {
  const listed = () => screen.queryAllByRole('button', { name: /^Text / }).map((b) => b.getAttribute('aria-label') ?? b.textContent);
  const two = () => { groups = [base, starCitizen]; };

  it('with one group there is no strip and every channel is listed', async () => {
    await show();
    expect(screen.queryByRole('navigation', { name: 'Game groups' })).toBeNull();
    expect(screen.queryByRole('combobox', { name: 'Game group' })).toBeNull();
  });

  it('lists only the selected group, starting at Server home', async () => {
    two();
    await show();
    expect(await screen.findByRole('navigation', { name: 'Game groups' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /^Text sc-chat$/ })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Star Citizen' }));
    expect(await screen.findByRole('button', { name: /^Text sc-chat$/ })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /^Text general$/ })).toBeNull();
    expect(useShell.getState().lastGroup).toEqual({ [COMMUNITY]: `${S}|g1` });
  });

  it('narrow screens pick the group from a dropdown instead', async () => {
    two();
    narrow(true);
    await show();
    expect(screen.queryByRole('navigation', { name: 'Game groups' })).toBeNull();
    fireEvent.change(screen.getByRole('combobox', { name: 'Game group' }), { target: { value: `${S}|g1` } });
    expect(await screen.findByRole('button', { name: /^Text sc-chat$/ })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /^Text general$/ })).toBeNull();
  });

  it('the filter searches every group', async () => {
    two();
    await show();
    fireEvent.change(screen.getByRole('textbox', { name: 'Filter channels' }), { target: { value: 'sc' } });
    expect(await screen.findByRole('button', { name: /^Text sc-chat$/ })).toBeTruthy();
    expect(listed()).toHaveLength(1);
  });

  it('a remembered group that is gone falls back to Server home', async () => {
    two();
    useShell.setState({ lastGroup: { [COMMUNITY]: `${S}|gone` } });
    await show();
    expect(screen.getByRole('button', { name: /^Server home/ }).getAttribute('aria-current')).toBe('true');
  });

  it('a remembered group still gone after asking again is forgotten', async () => {
    two();
    useShell.setState({ lastGroup: { [COMMUNITY]: `${S}|gone` } });
    await show();
    await waitFor(() => expect(useShell.getState().lastGroup).toEqual({}));
    expect(getGroups).toHaveBeenCalledTimes(2);
  });

  it("an opened channel's group the list does not have yet is fetched, then shown", async () => {
    two();
    getGroups.mockResolvedValueOnce([base]);
    useShell.setState({ lastGroup: { [COMMUNITY]: `${S}|g1` } });
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><NavigatorPanel {...({} as IDockviewPanelProps<ModuleParams>)} /></Tooltip.Provider></QueryClientProvider>);
    expect(await screen.findByRole('button', { name: /^Text sc-chat$/ })).toBeTruthy();
    expect(useShell.getState().lastGroup).toEqual({ [COMMUNITY]: `${S}|g1` });
  });

  it('searching names the base group Server home, as the strip does', async () => {
    two();
    await show();
    fireEvent.change(screen.getByRole('textbox', { name: 'Filter channels' }), { target: { value: 'e' } });
    expect(await screen.findByText('Server home')).toBeTruthy();
    expect(screen.queryByText('Community')).toBeNull();
  });
});

describe('the Forum entry', () => {
  it("leads the selected group's list and opens that group's board; forum channels get no row of their own", async () => {
    await show();
    const forum = await screen.findByRole('button', { name: /^Forum/ });
    expect(screen.queryByRole('button', { name: /fleet-ops/ })).toBeNull();
    expect(screen.queryByText('Every forum, by group and category')).toBeNull();
    fireEvent.click(forum);
    expect(openForumBoard).toHaveBeenCalledWith(COMMUNITY, `${COMMUNITY}#community`);
  });

  it('is left out for a group without a forum the member can see, and while filtering', async () => {
    groups = [base, starCitizen];
    await show();
    await screen.findByRole('button', { name: /^Forum/ });
    fireEvent.click(screen.getByRole('button', { name: 'Star Citizen' }));
    await screen.findByRole('button', { name: /^Text sc-chat$/ });
    expect(screen.queryByRole('button', { name: /^Forum/ })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /^Server home/ }));
    await screen.findByRole('button', { name: /^Forum/ });
    fireEvent.change(screen.getByRole('textbox', { name: 'Filter channels' }), { target: { value: 'fleet' } });
    await waitFor(() => expect(screen.queryByRole('button', { name: /^Forum/ })).toBeNull());
    expect(screen.queryByRole('button', { name: /fleet-ops/ })).toBeNull();
  });

  it('shows a dot while any of the forums has unread topics', async () => {
    forumUnread = true;
    await show();
    const forum = await screen.findByRole('button', { name: /^Forum/ });
    await waitFor(() => expect(within(forum).getByText('New posts')).toBeTruthy());
  });
});
