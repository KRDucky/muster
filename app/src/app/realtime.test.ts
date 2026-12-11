import { describe, expect, it, vi } from 'vitest';
import { QueryClient } from '@tanstack/react-query';
import type { RealtimeEvent } from '@/services/types';
import { qk } from '@/hooks/queries';

let push: (e: RealtimeEvent) => void = () => undefined;
let serverChanged: (serverId: string) => void = () => undefined;
vi.mock('@/services/container', () => ({
  services: () => ({
    servers: { subscribe: (cb: (serverId: string) => void) => { serverChanged = cb; return () => undefined; } },
    realtime: { subscribe: (listener: (e: RealtimeEvent) => void) => { push = listener; return () => undefined; } },
  }),
}));

const { bindRealtime } = await import('./realtime');

describe('bindRealtime', () => {
  it('refreshes the channel a deleted message was in, and the voice channel someone joined, changed or left', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    push({ type: 'message.deleted', messageId: 'm1', channelId: 'c1' });
    push({ type: 'voice.joined', communityId: 'k', channelId: 'v1', userId: 'u' });
    push({ type: 'voice.updated', communityId: 'k', channelId: 'v2', userId: 'u' });
    push({ type: 'voice.left', communityId: 'k', channelId: 'v3', userId: 'u' });
    expect(spy.mock.calls.map(([filters]) => filters?.queryKey)).toEqual([
      qk.messages('c1'), qk.rooms('v1'), qk.rooms('v2'), qk.rooms('v3'),
    ]);
  });

  it('forgets who "me" is when any server signs in or out', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    serverChanged('https://a.example');
    const keys = spy.mock.calls.map(([filters]) => filters?.queryKey);
    // Only that server's "me" and the primary one: never every server's at once.
    expect(keys).toContainEqual(qk.me('https://a.example'));
    expect(keys).toContainEqual(qk.me());
    expect(keys).not.toContainEqual(['me']);
  });

  it('reloads the community lists when a server signs in or out', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    serverChanged('https://a.example');
    const keys = spy.mock.calls.map(([filters]) => filters?.queryKey);
    for (const key of [qk.communities, ['groups'], ['channels'], ['channel']]) expect(keys).toContainEqual(key);
  });
});
