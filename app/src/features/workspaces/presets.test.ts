import { describe, expect, it } from 'vitest';
import type { Channel } from '@/types/models';
import type { ShellView, WorkspacePreset } from '@/types/workspace';
import { PRESET_TABS, buildPreset, isShown, layoutKey, presetContext } from './presets';
import { getModule } from './modules';

const panels = (p: WorkspacePreset) => p.columns.flatMap((c) => c.groups.flatMap((g) => g.panels));
const ch = (id: string, type: Channel['type'], archived = false): Channel =>
  ({ id, type, name: id, topic: '', communityId: 'k', groupId: null, categoryId: null, archived, unreadCount: 0, mentionCount: 0 });

describe('shell presets', () => {
  it('builds the four tabs in order', () => {
    expect(PRESET_TABS.map((t) => t.name)).toEqual(['Community', 'Operations', 'Events', 'Streaming']);
  });

  it("operations uses the community's channels", () => {
    const ps = panels(buildPreset('operations', { textChannelId: 't1', voiceChannelId: 'v1' }));
    expect(ps.find((p) => p.module === 'voice-room')?.params?.channelId).toBe('v1');
    expect(ps.find((p) => p.module === 'channel')?.params?.channelId).toBe('t1');
  });

  it('Home builds DMs beside the overview, with friends only on sample data', () => {
    const home = (live: boolean) => buildPreset('home', { textChannelId: null, voiceChannelId: null, live }).columns.map((c) => c.groups.map((g) => g.panels[0]!.module));
    expect(home(true)).toEqual([['direct-messages'], ['home-overview']]);
    expect(home(false)).toEqual([['direct-messages'], ['home-overview', 'friends']]);
  });

  it('live mode leaves out cards without a backend', () => {
    const mods = (live: boolean) => panels(buildPreset('operations', { textChannelId: 't1', voiceChannelId: 'v1', live })).map((p) => p.module);
    expect(mods(true)).not.toContain('objectives');
    expect(mods(true)).not.toContain('operation');
    expect(mods(true)).toContain('transmit-targets');
    expect(mods(false)).toEqual(expect.arrayContaining(['transmit-targets', 'operation', 'objectives']));
    expect(isShown('objectives', true)).toBe(false);
    expect(isShown('objectives', false)).toBe(true);
    expect(isShown('channel', true)).toBe(true);
  });

  it('omits cards with nothing to show', () => {
    const community = buildPreset('community', { textChannelId: null, voiceChannelId: null });
    expect(panels(community).some((p) => p.module === 'channel')).toBe(false);
    community.columns.forEach((c) => { expect(c.groups.length).toBeGreaterThan(0); c.groups.forEach((g) => expect(g.panels.length).toBe(1)); });
    const ops = buildPreset('operations', { textChannelId: null, voiceChannelId: null });
    expect(panels(ops).some((p) => p.module === 'voice-room' || p.module === 'channel')).toBe(false);
    ops.columns.forEach((c) => expect(c.groups.length).toBeGreaterThan(0));
  });

  it('every preset references registered modules, one panel per card', () => {
    const views: ShellView[] = ['home', 'community', 'operations', 'events', 'streaming'];
    views.forEach((v) => buildPreset(v, { textChannelId: 't', voiceChannelId: 'v' }).columns.forEach((c) => c.groups.forEach((g) => {
      expect(g.panels).toHaveLength(1);
      expect(() => getModule(g.panels[0]!.module)).not.toThrow();
    })));
  });

  it('presetContext prefers the last text channel, else the first by position', () => {
    const list = [ch('old', 'text', true), ch('v1', 'voice'), ch('a', 'text'), ch('b', 'text'), ch('v2', 'voice')];
    expect(presetContext(list)).toEqual({ textChannelId: 'a', voiceChannelId: 'v1', live: false });
    expect(presetContext(list, 'b')).toEqual({ textChannelId: 'b', voiceChannelId: 'v1', live: false });
    expect(presetContext(list, 'v2').textChannelId).toBe('a');
    expect(presetContext([])).toEqual({ textChannelId: null, voiceChannelId: null, live: false });
  });
});

describe('when the layout is rebuilt', () => {
  const list = [ch('v1', 'voice'), ch('a', 'text'), ch('b', 'text')];
  const key = (view: ShellView, channels: Channel[] | undefined, last?: string, community = 'k1', nonce = 0) =>
    layoutKey(view, community, channels, presetContext(channels ?? [], last), nonce);

  it('not when someone adds, renames or archives another channel', () => {
    expect(key('operations', [...list, ch('c', 'text'), ch('d', 'forum')])).toBe(key('operations', list));
    expect(key('community', [ch('v1', 'voice'), ch('a', 'text'), ch('b', 'text', true)])).toBe(key('community', list));
  });

  it('not when you open another text channel', () => {
    expect(key('community', list, 'b')).toBe(key('community', list, 'a'));
  });

  it('when the channels arrive, the community or view changes, a card appears or goes, or a rebuild is asked for', () => {
    const base = key('operations', list);
    expect(key('operations', undefined)).not.toBe(base);
    expect(key('operations', list, undefined, 'k2')).not.toBe(base);
    expect(key('events', list)).not.toBe(base);
    expect(key('operations', [ch('a', 'text')])).not.toBe(base); // the voice card goes
    expect(key('operations', list, undefined, 'k1', 1)).not.toBe(base);
  });

  it('Events and Streaming ignore the channel list', () => {
    expect(key('events', undefined)).toBe(key('events', list));
    expect(key('events', [ch('a', 'text')])).toBe(key('events', list));
    expect(key('streaming', undefined)).toBe(key('streaming', list));
  });

  it('Home ignores channels and community', () => {
    expect(key('home', list, undefined, 'k1')).toBe(key('home', undefined, undefined, 'k2'));
  });
});
