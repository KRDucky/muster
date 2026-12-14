import { act, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useEffect } from 'react';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';
import { useSession } from '@/stores/sessionStore';

const A = 'https://a.example';
const stream = (id: string, title: string) => ({ id: `${A}|${id}`, title, broadcasterId: `${A}|u1`, communityId: `${A}|k1`, channelId: `${A}|ch-${id}`, game: 'Ops', provider: 'p2p', viewerCount: 3, method: 'p2p', startedAt: '2026-12-12T00:00:00Z' });
vi.mock('@/features/workspaces/actions', () => ({ openModule: vi.fn(), replaceCard: vi.fn() }));
vi.mock('@/services/container', () => ({
  services: () => ({
    streaming: { listLive: async () => [stream('s1', 'Night ops'), stream('s2', 'Mining run')] },
    communities: { getChannel: async (id: string) => ({ id, name: id, type: 'stream' }) },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
// Records each chat's mount and unmount, so a channel switch can be seen to start a fresh chat.
const chats: string[] = [];
vi.mock('@/features/messaging/ChatView', () => ({
  ChatView: ({ channel }: { channel: { id: string } }) => {
    useEffect(() => { chats.push(`open ${channel.id}`); return () => { chats.push(`close ${channel.id}`); }; }, []);
    return <p>chat {channel.id}</p>;
  },
}));
const { StreamChatPanel, StreamPlayerPanel } = await import('./StreamingPanels');
const props = { params: {}, api: { isGroupActive: false, group: { api: {} } } } as unknown as IDockviewPanelProps<ModuleParams>;
const show = () => render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><StreamPlayerPanel {...props} /></Tooltip.Provider></QueryClientProvider>);

beforeEach(() => useSession.setState({ watchingStreamId: null }));
afterEach(() => vi.unstubAllEnvs());

describe('stream player', () => {
  it('the player shows the stream browser when nothing is on', async () => {
    show();
    expect(await screen.findByText('Night ops')).toBeTruthy();
    expect(screen.getByText('Mining run')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Theater mode' })).toBeNull();
  });

  it("a stream channel's player shows that channel's stream", async () => {
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><StreamPlayerPanel {...({ ...props, params: { channelId: `${A}|ch-s2` } } as IDockviewPanelProps<ModuleParams>)} /></Tooltip.Provider></QueryClientProvider>);
    expect(await screen.findByRole('button', { name: 'Theater mode' })).toBeTruthy();
    expect(screen.queryByText('Night ops')).toBeNull();
    // The chat card follows the session's stream, so the player makes its stream the watched one.
    expect(useSession.getState().watchingStreamId).toBe(`${A}|s2`);
  });

  it('a stream picked elsewhere is not undone by a player showing a channel', async () => {
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><StreamPlayerPanel {...({ ...props, params: { channelId: `${A}|ch-s2` } } as IDockviewPanelProps<ModuleParams>)} /></Tooltip.Provider></QueryClientProvider>);
    await screen.findByRole('button', { name: 'Theater mode' });
    act(() => useSession.getState().watch(`${A}|s1`));
    await new Promise((r) => setTimeout(r, 20));
    expect(useSession.getState().watchingStreamId).toBe(`${A}|s1`);
  });

  it('offers Go live and Viewers with sample data', async () => {
    useSession.setState({ watchingStreamId: `${A}|s1` });
    show();
    expect(await screen.findByRole('button', { name: 'Go live' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Viewers' })).toBeTruthy();
  });

  it('Viewers stays highlighted while its card is open, after the player is rebuilt', async () => {
    useSession.setState({ watchingStreamId: `${A}|s1` });
    const listeners: (() => void)[] = [];
    const containerApi = { panels: [{ api: { component: 'viewers' } }], onDidAddPanel: (f: () => void) => { listeners.push(f); return { dispose: () => undefined }; }, onDidRemovePanel: (f: () => void) => { listeners.push(f); return { dispose: () => undefined }; } };
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><StreamPlayerPanel {...({ ...props, containerApi } as unknown as IDockviewPanelProps<ModuleParams>)} /></Tooltip.Provider></QueryClientProvider>);
    expect((await screen.findByRole('button', { name: 'Viewers' })).getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByRole('button', { name: 'Go live' }).getAttribute('aria-pressed')).toBe('false');
  });

  it('Go live and Viewers are not offered on a live server', async () => {
    vi.stubEnv('VITE_API_MODE', 'http');
    useSession.setState({ watchingStreamId: `${A}|s1` });
    show();
    expect(await screen.findByRole('button', { name: 'Theater mode' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Go live' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Viewers' })).toBeNull();
  });
});

describe('stream chat', () => {
  it("starts a fresh chat for another stream's channel, so the old one finishes (its waiting read is sent)", async () => {
    chats.length = 0;
    useSession.setState({ watchingStreamId: `${A}|s1` });
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><StreamChatPanel /></Tooltip.Provider></QueryClientProvider>);
    await screen.findByText(`chat ${A}|ch-s1`);
    act(() => useSession.setState({ watchingStreamId: `${A}|s2` }));
    await screen.findByText(`chat ${A}|ch-s2`);
    // Back to a channel already loaded: no loading state in between to unmount the chat.
    act(() => useSession.setState({ watchingStreamId: `${A}|s1` }));
    await screen.findByText(`chat ${A}|ch-s1`);
    expect(chats).toEqual([`open ${A}|ch-s1`, `close ${A}|ch-s1`, `open ${A}|ch-s2`, `close ${A}|ch-s2`, `open ${A}|ch-s1`]);
  });
});
