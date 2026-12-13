import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { describe, expect, it } from 'vitest';
import type { Channel } from '@/types/models';
import { ChannelBody } from './ChannelPanel';

describe('radio net channels', () => {
  it('say how a net is used instead of opening blank', () => {
    const channel = { id: 'https://a.example|n1', name: 'command net', type: 'net', communityId: 'https://a.example|k1', archived: false } as Channel;
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><ChannelBody channel={channel} panel={{} as never} /></Tooltip.Provider></QueryClientProvider>);
    expect(screen.getByText('#command net is a radio net')).toBeTruthy();
  });
});
