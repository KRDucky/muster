import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useUi } from './uiStore';
import { useShell, sanitizeShell } from './shellStore';

const stored = new Map<string, string>();
vi.mock('@/services/container', () => ({ desktop: () => ({ storage: { get: async (k: string) => stored.get(k) ?? null, set: async (k: string, v: string) => { stored.set(k, v); }, remove: async () => undefined } }) }));

describe('shell store', () => {
  beforeEach(() => useShell.setState({ view: 'community', lastPreset: 'community', lastText: {} }));

  it('remembers the last preset across Home', () => {
    useShell.getState().showPreset('events');
    useShell.getState().goHome();
    expect(useShell.getState().view).toBe('home');
    useShell.getState().leaveHome();
    expect(useShell.getState().view).toBe('events');
  });

  it('unknown stored preset falls back', () => {
    expect(sanitizeShell({ view: 'ops', lastPreset: 'docs' })).toMatchObject({ view: 'community', lastPreset: 'community' });
    expect(sanitizeShell({ view: 'home', lastPreset: 'streaming' })).toMatchObject({ view: 'home', lastPreset: 'streaming' });
    expect(sanitizeShell(null)).toMatchObject({ view: 'community', lastPreset: 'community', lastText: {} });
  });

  it('restores the active community after a reload', async () => {
    useUi.setState({ activeCommunityId: 'k1' }); // saves the shell too, so the "previous run" is written after it
    stored.set('muster.shell.v1', JSON.stringify({ state: { view: 'events', lastPreset: 'events', lastText: {}, lastCommunity: 'k2' }, version: 1 }));
    await useShell.persist.rehydrate();
    expect(useUi.getState().activeCommunityId).toBe('k2');
    useUi.getState().set({ activeCommunityId: 'k3' });
    expect(useShell.getState().lastCommunity).toBe('k3');
  });

  it('opening something elsewhere switches view, queues it and asks for a rebuild', () => {
    useShell.setState({ view: 'events', lastPreset: 'events', pending: null, nonce: 0 });
    useShell.getState().openIn('community', { module: 'forum-board', params: { communityScope: 'k1' } });
    expect(useShell.getState()).toMatchObject({ view: 'community', lastPreset: 'community', pending: { module: 'forum-board' }, nonce: 1 });
    useShell.getState().openIn('home', { module: 'direct-messages', params: { channelId: 'd1' } });
    expect(useShell.getState()).toMatchObject({ view: 'home', lastPreset: 'community', nonce: 2 });
    useShell.getState().rebuild();
    expect(useShell.getState().nonce).toBe(3);
  });

  it('forgets the remembered community when none is active', () => {
    useUi.getState().set({ activeCommunityId: 'k5' });
    useUi.getState().set({ activeCommunityId: '' });
    expect(useShell.getState().lastCommunity).toBeNull();
  });

  it('remembers the last text channel per community', () => {
    useShell.getState().rememberText('k1', 'c1');
    useShell.getState().rememberText('k2', 'c2');
    expect(useShell.getState().lastText).toEqual({ k1: 'c1', k2: 'c2' });
  });

  it('remembers one game group per community and saves it', () => {
    useShell.setState({ lastGroup: {} });
    useShell.getState().rememberGroup('k1', 'g1');
    useShell.getState().rememberGroup('k2', 'g2');
    useShell.getState().rememberGroup('k1', 'g3');
    expect(useShell.getState().lastGroup).toEqual({ k1: 'g3', k2: 'g2' });
    expect(JSON.parse(stored.get('muster.shell.v1') ?? '{}').state.lastGroup).toEqual({ k1: 'g3', k2: 'g2' });
  });

  it('drops a stored lastGroup that is not a map of ids', () => {
    expect(sanitizeShell({ lastGroup: 5 }).lastGroup).toEqual({});
    expect(sanitizeShell({ lastGroup: { k: 3 } }).lastGroup).toEqual({});
    expect(sanitizeShell({ lastGroup: { k: 'g', j: null } }).lastGroup).toEqual({ k: 'g' });
  });
});
