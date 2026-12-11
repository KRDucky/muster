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
const { useTyping } = await import('@/stores/typingStore');
const message = (channelId: string, authorId: string | null) => ({
  id: 'm9', channelId, authorId, body: 'hi', markup: 'markdown' as const, createdAt: '2026-12-11T10:00:00Z', editedAt: null,
  replyToId: null, threadReplyCount: 0, pinned: false, reactions: [], attachments: [], embeds: [],
});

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

  it('refreshes unread counts when a message arrives or a channel is read', () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, 'invalidateQueries');
    bindRealtime(qc);
    push({ type: 'message.created', message: message('c1', 'u1') });
    push({ type: 'channel.read', channelId: 'c2', lastReadId: 'm1' });
    const keys = spy.mock.calls.map(([filters]) => filters?.queryKey);
    expect(keys).toContainEqual(qk.messages('c1'));
    expect(keys.filter((k) => JSON.stringify(k) === '["channels"]')).toHaveLength(2);
  });

  it("tracks typing and clears it when the member's message arrives", () => {
    const qc = new QueryClient();
    bindRealtime(qc);
    push({ type: 'typing.started', channelId: 'c7', userId: 'u2' });
    expect(useTyping.getState().typingIn('c7')).toEqual(['u2']);
    push({ type: 'message.created', message: message('c7', 'u2') });
    expect(useTyping.getState().typingIn('c7')).toEqual([]);
  });
});
