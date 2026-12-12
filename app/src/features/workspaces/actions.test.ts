import { describe, expect, it, vi } from 'vitest';
import type { DockviewApi } from 'dockview';
import { useShell } from '@/stores/shellStore';
import { bindDockviewApi, openChannel, openForumBoard, unbindDockviewApi } from './actions';

const getChannel = vi.fn(async (id: string) => ({ id, name: `name-${id}`, type: id.startsWith('v') ? 'voice' : 'text', communityId: 'k1' }));
vi.mock('@/services/container', () => ({
  services: () => ({ communities: { getChannel: (id: string) => getChannel(id), markRead: async () => undefined } }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));

const channelPanel = (channelId: string) => ({ api: { component: 'channel', isActive: true, updateParameters: vi.fn(), setTitle: vi.fn(), setActive: vi.fn() }, params: { channelId } });

describe('openChannel', () => {
  it('opening a channel retargets the channel card instead of adding a tab', async () => {
    const card = channelPanel('c1');
    const api = { panels: [card], activePanel: card, addPanel: vi.fn() } as unknown as DockviewApi;
    bindDockviewApi(api);
    await openChannel('c2');
    expect(card.api.updateParameters).toHaveBeenCalledWith({ channelId: 'c2' });
    expect(card.api.setTitle).toHaveBeenCalledWith('name-c2');
    expect(api.addPanel).not.toHaveBeenCalled();
    expect(api.panels).toHaveLength(1);
    unbindDockviewApi(api);
  });

  it('remembers the last text channel per community', async () => {
    useShell.setState({ lastText: {} });
    const card = channelPanel('c1');
    const api = { panels: [card], activePanel: card, addPanel: vi.fn() } as unknown as DockviewApi;
    bindDockviewApi(api);
    await openChannel('c9');
    await openChannel('v1');
    expect(useShell.getState().lastText).toEqual({ k1: 'c9' });
    unbindDockviewApi(api);
  });
});

describe('openForumBoard', () => {
  it('points an open board at the community asked for, instead of showing the one it had', () => {
    const board = { api: { component: 'forum-board', updateParameters: vi.fn(), setActive: vi.fn() }, params: { communityScope: 'https://a.example|k1' } };
    const api = { panels: [board], activePanel: null, addPanel: vi.fn() } as unknown as DockviewApi;
    bindDockviewApi(api);
    openForumBoard('https://a.example|k2');
    expect(board.api.updateParameters).toHaveBeenCalledWith({ communityScope: 'https://a.example|k2' });
    expect(board.api.setActive).toHaveBeenCalled();
    expect(api.addPanel).not.toHaveBeenCalled();
    unbindDockviewApi(api);
  });
});
