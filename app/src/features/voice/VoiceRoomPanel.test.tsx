import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { describe, expect, it, vi } from 'vitest';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';

const room = (id: string, name: string) => ({ id, channelId: 'v1', name, participantIds: [], limit: null, temporary: false, locked: false, ownerId: null });
vi.mock('@/features/workspaces/actions', () => ({ openChannel: vi.fn(), openModule: vi.fn() }));
vi.mock('@/services/container', () => ({
  services: () => ({ voiceDirectory: { listRooms: async () => [room('r1', 'Alpha squad'), room('r2', 'Bravo squad')] }, identity: { getUsers: async () => [] }, communities: { getRoles: async () => [] } }),
  media: () => ({}),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { VoiceRoomPanel } = await import('./VoicePanels');

const show = (params: object) => render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><VoiceRoomPanel {...({ params } as unknown as IDockviewPanelProps<ModuleParams>)} /></Tooltip.Provider></QueryClientProvider>);

describe('voice card', () => {
  it('a room that closed says so, above the rooms still open', async () => {
    show({ channelId: 'v1', roomId: 'gone' });
    expect(await screen.findByText('Room closed')).toBeTruthy();
    expect(screen.getByText('Alpha squad')).toBeTruthy();
  });

  it('a voice channel with no room picked lists its rooms to join', async () => {
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><VoiceRoomPanel {...({ params: { channelId: 'v1' } } as unknown as IDockviewPanelProps<ModuleParams>)} /></Tooltip.Provider></QueryClientProvider>);
    expect(await screen.findByText('Alpha squad')).toBeTruthy();
    expect(screen.getByText('Bravo squad')).toBeTruthy();
    expect(screen.queryByText('Room closed')).toBeNull();
  });
});
