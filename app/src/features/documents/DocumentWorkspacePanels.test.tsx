import { render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DocumentNode } from '@/types/models';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const D = `${A}|d1`;
const node: DocumentNode = { id: `${A}|p1`, spaceId: D, parentId: null, title: 'Comms', status: 'published', revision: 2, updatedAt: '2026-12-10T00:00:00Z', publishedAt: null };
const channel = { id: D, name: 'wiki', type: 'documents', communityId: `${A}|k1`, archived: false };
const documents = { listTree: vi.fn(async () => [node]), getContent: vi.fn(async (id: string) => ({ id, markdown: 'Text', revision: 2 })), listComments: vi.fn(async () => []) };
vi.mock('@/services/container', () => ({
  services: () => ({
    documents,
    communities: { getMyPermissions: async () => ['*'], listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing' }], getChannels: async () => [channel], getChannel: async () => channel },
    identity: { me: async () => ({ id: `${A}|u1` }), getUsers: async () => [] },
    servers: { list: async () => [], state: () => 'authenticated' },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { DocumentEditorPanel, DocumentTreePanel } = await import('./DocumentPanels');
const wrap = (el: React.ReactNode) => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider>{el}</Tooltip.Provider></QueryClientProvider>);

beforeEach(() => { vi.clearAllMocks(); useUi.setState({ selectedDocument: { id: node.id, channelId: D } }); });

describe('documents workspace panels', () => {
  it('the editor panel shows the selected page, not an id from a saved layout that names no server', async () => {
    wrap(<DocumentEditorPanel {...({ params: { documentId: 'comms' } } as unknown as IDockviewPanelProps<ModuleParams>)} />);
    await waitFor(() => expect(documents.getContent).toHaveBeenCalledWith(node.id));
    expect(documents.getContent).not.toHaveBeenCalledWith('comms');
  });

  it('the tree panel is a tree only, so one page never has two editors', async () => {
    wrap(<DocumentTreePanel />);
    expect(await screen.findByRole('button', { name: /Comms/ })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Markdown' })).toBeNull();
    expect(screen.queryByRole('tablist', { name: 'Page views' })).toBeNull();
  });
});
