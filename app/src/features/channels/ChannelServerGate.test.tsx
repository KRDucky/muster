import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { describe, expect, it } from 'vitest';
import type { Channel } from '@/types/models';
import { ChannelServerGate } from './ChannelPanel';

const gated = (channel: Partial<Channel>) => render(
  <QueryClientProvider client={new QueryClient()}>
    <ChannelServerGate channel={{ name: 'x', archived: false, ...channel } as Channel}><p>private messages</p></ChannelServerGate>
  </QueryClientProvider>,
);

describe('ChannelServerGate', () => {
  it('hides a conversation from a server I am not signed in to', () => {
    gated({ id: 'https://gone.example|dm1', type: 'dm', communityId: null });
    expect(screen.queryByText('private messages')).toBeNull();
  });

  it('hides a channel whose community the list no longer has (signed out of its server)', () => {
    gated({ id: 'https://gone.example|c1', type: 'text', communityId: 'https://gone.example|k1' });
    expect(screen.queryByText('private messages')).toBeNull();
  });
});
