import { fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { describe, expect, it, vi } from 'vitest';
import { useSession } from '@/stores/sessionStore';

const openModule = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openModule: (...a: unknown[]) => openModule(...a), openChannel: vi.fn() }));
vi.mock('@/services/container', () => ({
  services: () => ({ voiceDirectory: { listRooms: async () => [] }, realtime: { state: () => 'online', subscribe: () => () => undefined }, servers: { list: async () => [], state: () => 'authenticated', subscribe: () => () => undefined } }),
  media: () => ({}),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { VoiceBar } = await import('./VoiceBar');

describe('voice bar', () => {
  it('an active call can be brought back from the voice bar', () => {
    useSession.setState({ call: { id: 'c', title: 'Alpha', participantIds: [], video: true } as never });
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><VoiceBar /></Tooltip.Provider></QueryClientProvider>);
    fireEvent.click(screen.getByRole('button', { name: 'In call · Alpha' }));
    expect(openModule).toHaveBeenCalledWith('call');
  });
});
