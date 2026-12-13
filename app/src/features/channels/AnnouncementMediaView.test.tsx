import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Attachment, Channel, Message } from '@/types/models';
import { ApiError } from '@/services/http/client';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const announcement: Message = {
  id: `${A}|m1`, channelId: `${A}|a1`, authorId: `${A}|u2`, body: 'Op tonight', markup: 'markdown', createdAt: '2026-12-11T10:00:00Z', editedAt: null,
  replyToId: null, threadReplyCount: 0, pinned: false, reactions: [], attachments: [], embeds: [],
};
const messaging = {
  listMessages: vi.fn(async () => ({ items: [announcement], nextCursor: null })),
  setReaction: vi.fn(async (): Promise<void> => undefined),
  send: vi.fn(async () => announcement),
};
const files = {
  listMedia: vi.fn(async (): Promise<Attachment[]> => []),
  upload: vi.fn(async (_channelId: string, f: File) => ({ id: `${A}|${f.name}`, name: f.name }) as unknown as Attachment),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    messaging, files,
    identity: { me: async () => ({ id: `${A}|u1` }), getUsers: async () => [] },
    communities: { listMyCommunities: async () => [] },
  }),
}));
const { AnnouncementView, MediaView } = await import('./ChannelViews');

const wrap = (ui: React.ReactNode) => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider>{ui}</Tooltip.Provider></QueryClientProvider>);
const toasts = () => useUi.getState().toasts.map((t) => t.text);

beforeEach(() => { vi.clearAllMocks(); useUi.setState({ toasts: [] }); });

describe('announcements', () => {
  it("says why an acknowledgement didn't go through", async () => {
    messaging.setReaction.mockRejectedValueOnce(new ApiError('rate_limited', 'Slow down a little.', 429));
    wrap(<AnnouncementView channel={{ id: `${A}|a1`, name: 'news', type: 'announcement', communityId: `${A}|k1` } as Channel} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Acknowledge' }));
    await waitFor(() => expect(toasts()).toContain('Slow down a little.'));
  });
});

describe('gallery upload', () => {
  const pick = async (names: string[]) => {
    wrap(<MediaView channel={{ id: `${A}|g1`, name: 'shots', type: 'media', communityId: `${A}|k1` } as Channel} />);
    await screen.findByText('Nothing here yet');
    const input = screen.getByLabelText('Choose images or videos to upload');
    fireEvent.change(input, { target: { files: names.map((n) => new File(['x'], n, { type: 'image/png' })) } });
  };

  it('posts the files that uploaded and names the ones that failed', async () => {
    files.upload.mockImplementation(async (_c, f) => {
      if (f.name === 'bad.png') throw new Error('Too large');
      return { id: `${A}|${f.name}`, name: f.name } as unknown as Attachment;
    });
    await pick(['a.png', 'bad.png', 'b.png']);
    await waitFor(() => expect(messaging.send).toHaveBeenCalledWith(`${A}|g1`, '', { attachmentIds: [`${A}|a.png`, `${A}|b.png`] }));
    await waitFor(() => expect(toasts().join(' ')).toContain('bad.png'));
  });

  it('says when files beyond 10 were left out', async () => {
    files.upload.mockImplementation(async (_c, f) => ({ id: `${A}|${f.name}`, name: f.name }) as unknown as Attachment);
    await pick(Array.from({ length: 12 }, (_, i) => `f${i}.png`));
    await waitFor(() => expect(messaging.send).toHaveBeenCalled());
    expect(files.upload).toHaveBeenCalledTimes(10);
    await waitFor(() => expect(toasts().join(' ')).toMatch(/2 files were left out/));
  });
});
