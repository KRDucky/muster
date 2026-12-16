import { describe, expect, it, vi } from 'vitest';
import type { DockviewApi } from 'dockview-react';
import { useShell } from '@/stores/shellStore';
import { applyPending, bindDockviewApi, contentGroup, moduleHome, replaceCard, openChannel, openConversation, openForumBoard, openModule, retargetStaleChannel, routeOpen, unbindDockviewApi } from './actions';

const getChannel = vi.fn(async (id: string) => ({ id, name: `name-${id}`, groupId: id === 'c7' ? 'g7' : null, type: id.startsWith('v') ? 'voice' : id.startsWith('d') ? 'dm' : id.startsWith('f') ? 'forum' : id.startsWith('cal') ? 'calendar' : 'text', communityId: id.startsWith('d') ? null : 'k1' }));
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

  it("selects the opened channel's game group in its community", async () => {
    useShell.setState({ lastGroup: { k2: 'g2' } });
    const card = channelPanel('c1');
    const api = { panels: [card], activePanel: card, addPanel: vi.fn(), groups: [] } as unknown as DockviewApi;
    bindDockviewApi(api);
    await openChannel('c7');
    expect(useShell.getState().lastGroup).toEqual({ k1: 'g7', k2: 'g2' });
    await openChannel('v1');
    expect(useShell.getState().lastGroup).toEqual({ k1: 'k1#community', k2: 'g2' });
    await openChannel('d1');
    expect(useShell.getState().lastGroup).toEqual({ k1: 'k1#community', k2: 'g2' });
    unbindDockviewApi(api);
  });
});

describe('openForumBoard', () => {
  it('points an open board at the community and group asked for, instead of showing the one it had', () => {
    const board = { api: { component: 'forum-board', updateParameters: vi.fn(), setActive: vi.fn() }, params: { communityScope: 'https://a.example|k1' } };
    const api = { panels: [board], activePanel: null, addPanel: vi.fn() } as unknown as DockviewApi;
    bindDockviewApi(api);
    openForumBoard('https://a.example|k2', 'https://a.example|g7');
    expect(board.api.updateParameters).toHaveBeenCalledWith({ communityScope: 'https://a.example|k2', groupScope: 'https://a.example|g7' });
    expect(board.api.setActive).toHaveBeenCalled();
    expect(api.addPanel).not.toHaveBeenCalled();
    unbindDockviewApi(api);
  });
});

type FakeGroup = { width: number; height: number; panels: FakePanel[] };
type FakePanel = { id: string; group?: FakeGroup; params?: object; api: { component: string; close: ReturnType<typeof vi.fn>; setActive: ReturnType<typeof vi.fn>; updateParameters: ReturnType<typeof vi.fn>; isActive?: boolean; setTitle?: ReturnType<typeof vi.fn> } };
const fp = (component: string, params: object = {}): FakePanel => ({ id: `${component}-1`, params, api: { component, close: vi.fn(), setActive: vi.fn(), updateParameters: vi.fn(), setTitle: vi.fn() } });
const fg = (w: number, h: number, ...panels: FakePanel[]): FakeGroup => { const g = { width: w, height: h, panels }; panels.forEach((p) => { p.group = g; }); return g; };
const fakeDock = (...groups: FakeGroup[]) => {
  const added: { component: string; position: unknown }[] = [];
  const api = {
    groups,
    get panels() { return groups.flatMap((g) => g.panels); },
    activePanel: groups[0]!.panels[0],
    addPanel: vi.fn((o: { id: string; component: string; params: object; position?: { referenceGroup?: FakeGroup } }) => { const p = fp(o.component, o.params); const g = o.position?.referenceGroup ?? groups[0]!; g.panels.push(p); p.group = g; added.push({ component: o.component, position: o.position }); return p; }),
  };
  return { api: api as unknown as DockviewApi, added };
};

describe('where things open', () => {
  it('the content card is the channel card, else the largest card that is not the channel list', () => {
    const nav = fg(200, 800, fp('navigator'));
    const chat = fg(600, 400, fp('channel'));
    const big = fg(900, 800, fp('calendar'));
    expect(contentGroup([nav, big, chat] as never)).toBe(chat);
    expect(contentGroup([fg(2000, 2000, fp('navigator')), big, fg(100, 100, fp('members'))] as never)).toBe(big);
    expect(contentGroup([nav] as never)).toBeUndefined();
  });

  it('routes: an open single panel is shown, Community replaces its content card, anything else goes to Community (DMs to Home)', () => {
    expect(routeOpen('events', 'event-details', { existing: true, content: true })).toBe('existing');
    expect(routeOpen('community', 'forum-board', { existing: false, content: true })).toBe('content');
    expect(routeOpen('events', 'forum-board', { existing: false, content: true })).toEqual({ view: 'community' });
    expect(routeOpen('community', 'channel', { existing: false, content: false })).toEqual({ view: 'community' });
    expect(routeOpen('community', 'direct-messages', { existing: false, content: true })).toEqual({ view: 'home' });
    expect(routeOpen('home', 'direct-messages', { existing: false, content: true })).toBe('content');
  });

  it('opening a module on Community replaces the content card, never the channel list', () => {
    useShell.setState({ view: 'community' });
    const nav = fp('navigator'); const chat = fp('channel', { channelId: 'c1' });
    const { api, added } = fakeDock(fg(200, 800, nav), fg(800, 800, chat), fg(250, 800, fp('members')));
    (api as unknown as { activePanel: FakePanel }).activePanel = nav; // a click in the channel list made it active
    bindDockviewApi(api);
    openModule('forum-board', { communityScope: 'k1' });
    expect(added[0]).toMatchObject({ component: 'forum-board', position: { referenceGroup: chat.group, direction: 'within' } });
    expect(chat.api.close).toHaveBeenCalled();
    expect(nav.api.close).not.toHaveBeenCalled();
    unbindDockviewApi(api);
  });

  it('a channel clicked on Events opens in Community instead of burying the channel list', async () => {
    useShell.setState({ view: 'events', lastPreset: 'events', pending: null, nonce: 0 });
    const nav = fp('navigator');
    const { api } = fakeDock(fg(200, 800, nav), fg(900, 800, fp('calendar')));
    bindDockviewApi(api);
    await openChannel('c5');
    expect(api.addPanel).not.toHaveBeenCalled();
    expect(useShell.getState()).toMatchObject({ view: 'community', pending: { module: 'channel', params: { channelId: 'c5' } } });
    unbindDockviewApi(api);
  });

  it('messaging a member goes to Home with that conversation', () => {
    useShell.setState({ view: 'community', lastPreset: 'community', pending: null });
    const { api } = fakeDock(fg(200, 800, fp('navigator')), fg(800, 800, fp('channel')), fg(250, 800, fp('members')));
    bindDockviewApi(api);
    openConversation('d1');
    expect(api.addPanel).not.toHaveBeenCalled();
    expect(useShell.getState()).toMatchObject({ view: 'home', pending: { module: 'direct-messages', params: { channelId: 'd1' } } });
    unbindDockviewApi(api);
  });

  it('the forums row on Events goes to Community', () => {
    useShell.setState({ view: 'events', lastPreset: 'events', pending: null });
    const { api } = fakeDock(fg(200, 800, fp('navigator')), fg(900, 800, fp('calendar')));
    bindDockviewApi(api);
    openForumBoard('k1', 'k1#community');
    expect(useShell.getState()).toMatchObject({ view: 'community', pending: { module: 'forum-board', params: { communityScope: 'k1', groupScope: 'k1#community' } } });
    unbindDockviewApi(api);
  });
});

describe('review follow-ups', () => {
  it('a dock replaced while the channel loads is the one that gets the channel', async () => {
    const old = channelPanel('c1'); const fresh = channelPanel('c1');
    const oldApi = { panels: [old], activePanel: old, addPanel: vi.fn() } as unknown as DockviewApi;
    const newApi = { panels: [fresh], activePanel: fresh, addPanel: vi.fn() } as unknown as DockviewApi;
    bindDockviewApi(oldApi);
    const opening = openChannel('c2');
    unbindDockviewApi(oldApi); bindDockviewApi(newApi);
    await opening;
    expect(old.api.updateParameters).not.toHaveBeenCalled();
    expect(fresh.api.updateParameters).toHaveBeenCalledWith({ channelId: 'c2' });
    unbindDockviewApi(newApi);
  });

  it('an unread direct message opens on Home, not in Community', async () => {
    useShell.setState({ view: 'home', lastPreset: 'community', pending: null });
    const { api } = fakeDock(fg(800, 800, fp('direct-messages')), fg(300, 800, fp('home-overview')));
    bindDockviewApi(api);
    await openChannel('d7');
    const dms = api.panels.find((p) => p.api.component === 'direct-messages')!;
    expect(dms.api.updateParameters).toHaveBeenCalledWith({ channelId: 'd7' });
    expect(useShell.getState().view).toBe('home');
    unbindDockviewApi(api);
  });

  it('a channel card left on an archived or deleted channel moves to the fallback', () => {
    const card = fp('channel', { channelId: 'gone' });
    const { api } = fakeDock(fg(200, 800, fp('navigator')), fg(800, 800, card));
    bindDockviewApi(api);
    retargetStaleChannel(new Set(['a', 'b']), 'a');
    expect(card.api.updateParameters).toHaveBeenCalledWith({ channelId: 'a' });
    const live = fp('channel', { channelId: 'b' });
    const other = fakeDock(fg(800, 800, live)).api;
    bindDockviewApi(other);
    retargetStaleChannel(new Set(['a', 'b']), 'a');
    expect(live.api.updateParameters).not.toHaveBeenCalled();
    unbindDockviewApi(other);
  });
});

describe('each layout opens what belongs to it', () => {
  it('a call opens in whatever layout you are on', () => {
    expect(routeOpen('events', 'call', { existing: false, content: true })).toBe('content');
    expect(routeOpen('home', 'call', { existing: false, content: true })).toBe('content');
  });

  it('moduleHome maps every module', () => {
    const table: Record<string, string> = {
      'direct-messages': 'home', friends: 'home', 'steam-friends': 'home',
      'voice-room': 'operations', 'transmit-targets': 'operations', operation: 'operations', objectives: 'operations',
      calendar: 'events', 'event-details': 'events', availability: 'events',
      'stream-player': 'streaming', 'stream-chat': 'streaming', viewers: 'streaming', broadcast: 'streaming',
      channel: 'community', 'forum-board': 'community', administration: 'community', capabilities: 'community', connections: 'community',
    };
    for (const [m, v] of Object.entries(table)) expect([m, moduleHome(m as never)]).toEqual([m, v]);
  });

  it('a voice channel on Operations goes to the voice card', async () => {
    useShell.setState({ view: 'operations', pending: null });
    const chat = fp('channel', { channelId: 'c1' }); const voice = fp('voice-room', { channelId: 'v0' });
    const { api } = fakeDock(fg(200, 800, fp('navigator')), fg(800, 400, voice), fg(800, 400, chat));
    bindDockviewApi(api);
    await openChannel('v1');
    expect(voice.api.updateParameters).toHaveBeenCalledWith({ channelId: 'v1' });
    expect(chat.api.updateParameters).not.toHaveBeenCalled();
    await openChannel('c5');
    expect(chat.api.updateParameters).toHaveBeenCalledWith({ channelId: 'c5' });
    expect(useShell.getState().view).toBe('operations');
    unbindDockviewApi(api);
  });

  it('a forum on Operations goes to Community', async () => {
    useShell.setState({ view: 'operations', pending: null });
    const chat = fp('channel', { channelId: 'c1' });
    const { api } = fakeDock(fg(200, 800, fp('navigator')), fg(800, 400, chat));
    bindDockviewApi(api);
    await openChannel('f1');
    expect(chat.api.updateParameters).not.toHaveBeenCalled();
    expect(useShell.getState().view).toBe('community');
    expect(useShell.getState().pending).toEqual({ module: 'channel', params: { channelId: 'f1' } });
    unbindDockviewApi(api);
  });

  it('a calendar channel on Events scopes the calendar card', async () => {
    useShell.setState({ view: 'events', pending: null });
    const cal = fp('calendar');
    const { api } = fakeDock(fg(200, 800, fp('navigator')), fg(900, 800, cal), fg(300, 800, fp('event-details')));
    bindDockviewApi(api);
    await openChannel('cal1');
    expect(cal.api.updateParameters).toHaveBeenCalledWith({ channelId: 'cal1' });
    expect(useShell.getState().view).toBe('events');
    unbindDockviewApi(api);
  });

  it('event details opened from Home switches to Events and shows it there', () => {
    useShell.setState({ view: 'home', pending: null });
    const { api } = fakeDock(fg(800, 800, fp('direct-messages')), fg(300, 800, fp('unread')));
    bindDockviewApi(api);
    openModule('event-details');
    expect(useShell.getState().view).toBe('events');
    expect(useShell.getState().pending).toEqual({ module: 'event-details', params: {} });
    unbindDockviewApi(api);
  });
});

describe('replaceCard', () => {
  it("Viewers takes the chat card's place, not the player's", () => {
    const player = fp('stream-player'); const chat = fp('stream-chat');
    const { api, added } = fakeDock(fg(1200, 800, player), fg(400, 800, chat));
    bindDockviewApi(api);
    replaceCard('viewers', ['stream-chat', 'viewers', 'broadcast']);
    expect(added).toEqual([{ component: 'viewers', position: expect.objectContaining({ referenceGroup: api.groups[1], direction: 'within' }) }]);
    expect(chat.api.close).toHaveBeenCalled();
    expect(player.api.close).not.toHaveBeenCalled();
    unbindDockviewApi(api);
  });

  it('Go live or Viewers opened from another layout lands in the side card once Streaming is built', () => {
    const player = fp('stream-player'); const chat = fp('stream-chat');
    const { api, added } = fakeDock(fg(1200, 800, player), fg(400, 800, chat));
    bindDockviewApi(api);
    applyPending(api, { module: 'broadcast', params: {} });
    expect(added).toEqual([{ component: 'broadcast', position: expect.objectContaining({ referenceGroup: api.groups[1] }) }]);
    expect(player.api.close).not.toHaveBeenCalled();
    unbindDockviewApi(api);
  });
});
