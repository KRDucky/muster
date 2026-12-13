import { render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const later = new Date(Date.now() + 3_600_000).toISOString();
const notifications = {
  list: vi.fn(async () => [{ id: 'n1', kind: 'mention', title: 'Bob mentioned you', body: 'hi', createdAt: '2026-12-11T10:00:00Z', read: false, snoozedUntil: later, target: {} }]),
};
const documents = { getDocument: vi.fn() };
vi.mock('@/services/container', () => ({ services: () => ({ notifications, documents }) }));
const openChannel = vi.fn();
const openModule = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openChannel: (id: string) => openChannel(id), openModule: (id: string) => openModule(id) }));

const { NotificationsPanel, openTarget } = await import('./OverviewPanels');
const { useUi } = await import('@/stores/uiStore');
const A = 'https://a.example';
const docNote = { id: 'n2', kind: 'document', title: 'Comms changed', body: '', createdAt: '2026-12-11T10:00:00Z', read: false, target: { documentId: `${A}|p1` } } as never;

describe('notifications panel', () => {
  it('says all caught up when everything is snoozed', async () => {
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><NotificationsPanel /></Tooltip.Provider></QueryClientProvider>);
    expect(await screen.findByText('All caught up')).toBeTruthy();
  });

  describe('a document notification without a channel', () => {
    beforeEach(() => { vi.clearAllMocks(); useUi.setState({ selectedDocument: null }); });

    it("opens the document in its own channel, so editors can edit", async () => {
      documents.getDocument.mockResolvedValue({ id: `${A}|p1`, spaceId: `${A}|d1` });
      openTarget(docNote);
      await waitFor(() => expect(openChannel).toHaveBeenCalledWith(`${A}|d1`));
      expect(useUi.getState().selectedDocument).toEqual({ id: `${A}|p1`, channelId: `${A}|d1` });
      expect(openModule).not.toHaveBeenCalled();
    });

    it('opens it on its own when its channel cannot be found', async () => {
      documents.getDocument.mockRejectedValue(new Error('gone'));
      openTarget(docNote);
      await waitFor(() => expect(openModule).toHaveBeenCalledWith('document-editor'));
      expect(useUi.getState().selectedDocument).toEqual({ id: `${A}|p1`, channelId: null });
    });
  });
});
