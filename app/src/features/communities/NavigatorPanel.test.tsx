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
const channel = (id: string, name: string, extra: Partial<Channel> = {}) =>
  ({ id: `${S}|${id}`, communityId: COMMUNITY, name, type: 'text', unreadCount: 0, mentionCount: 0, archived: false, ...extra } as Channel);
const channels = [channel('c1', 'general', { unreadCount: 3 }), channel('c2', 'ops')];
const groups: GameGroup[] = [{ id: `${COMMUNITY}#community`, communityId: COMMUNITY, name: 'Community', game: null, categories: [{ id: `${S}|cat1`, name: 'Text', channelIds: channels.map((c) => c.id) }] } as unknown as GameGroup];

vi.mock('@/services/container', () => ({
  services: () => ({
    communities: {
      listMyCommunities: async () => [{ id: COMMUNITY, instanceId: S, name: 'Weekend Wing', myRole: role } as Community],
      listInstances: async () => [{ id: S, host: 'a.example', latencyMs: null }],
      getGroups: async () => groups,
      getChannels: async () => channels,
      markRead, deleteChannel,
    },
    servers: { state: () => 'authenticated', capabilities: async () => null },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const openChannel = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openChannel: (...a: unknown[]) => openChannel(...a), openForumBoard: vi.fn(), openModule: vi.fn() }));
const { NavigatorPanel } = await import('./CommunityPanels');
const { useUi } = await import('@/stores/uiStore');
const { useSettings } = await import('@/stores/settingsStore');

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
  markRead.mockClear(); deleteChannel.mockClear();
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
