import { fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';
import { useSession } from '@/stores/sessionStore';
import { useShell } from '@/stores/shellStore';
import { useUi } from '@/stores/uiStore';

const openChannel = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openChannel: (id: string) => openChannel(id), openModule: vi.fn() }));
vi.mock('@/services/container', () => ({
  services: () => ({ communities: { getChannel: async (id: string) => ({ id, name: 'general', type: 'text', communityId: 'k1' }) }, identity: { getUsers: async () => [] } }),
  media: () => ({}),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { CallPanel } = await import('./VoicePanels');
const show = () => render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><CallPanel {...({} as IDockviewPanelProps<ModuleParams>)} /></Tooltip.Provider></QueryClientProvider>);

beforeEach(() => {
  useUi.setState({ activeCommunityId: 'k1' });
  useSession.setState({ call: { id: 'call1', title: 'Alpha', participantIds: [], video: true } as never });
});

describe('call card', () => {
  it('the call card offers the way back to the channel', async () => {
    useShell.setState({ lastText: { k1: 'c1' } });
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Back to #general' }));
    expect(openChannel).toHaveBeenCalledWith('c1');
  });

  it('has no way back when no channel was used', () => {
    useShell.setState({ lastText: {} });
    show();
    expect(screen.queryByRole('button', { name: /^Back to/ })).toBeNull();
  });
});
