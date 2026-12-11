import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { describe, expect, it, vi } from 'vitest';
import type { Channel } from '@/types/models';

const A = 'https://a.example';
const dm = (id: string, name: string): Channel => ({ id: `${A}|${id}`, type: 'dm', name, topic: '', communityId: null, groupId: null, categoryId: null, archived: false, unreadCount: 0, mentionCount: 0 });
const communities = { listDirectChannels: vi.fn(async (): Promise<Channel[]> => []) };
vi.mock('@/services/container', () => ({ services: () => ({ communities }) }));
vi.mock('./ChatView', () => ({ ChatView: ({ channel }: { channel: Channel }) => <div>chat with {channel.name}</div> }));

const { DirectMessagesPanel } = await import('./DirectMessagesPanel');
const props = (channelId?: string) => ({ params: channelId ? { channelId } : {}, api: { updateParameters: vi.fn() } }) as never;
const show = (p: never) => render(<QueryClientProvider client={new QueryClient()}><DirectMessagesPanel {...(p as Parameters<typeof DirectMessagesPanel>[0])} /></QueryClientProvider>);

describe('direct messages panel', () => {
  it('selects the first conversation, not a mock one', async () => {
    communities.listDirectChannels.mockResolvedValue([dm('d1', 'Bob'), dm('d2', 'Cy')]);
    show(props());
    expect(await screen.findByText('chat with Bob')).toBeTruthy();
  });

  it('opens the conversation named in its parameters', async () => {
    communities.listDirectChannels.mockResolvedValue([dm('d1', 'Bob'), dm('d2', 'Cy')]);
    show(props(`${A}|d2`));
    expect(await screen.findByText('chat with Cy')).toBeTruthy();
  });

  it('says there are no conversations yet', async () => {
    communities.listDirectChannels.mockResolvedValue([]);
    show(props());
    expect(await screen.findByText('No conversations yet')).toBeTruthy();
  });
});
