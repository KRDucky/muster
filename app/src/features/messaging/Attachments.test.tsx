import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Attachment, Channel, Message } from '@/types/models';
import { ApiError } from '@/services/http/client';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const CH = `${A}|c1`;
const files = {
  upload: vi.fn(), download: vi.fn(async () => new Blob(['img'], { type: 'image/png' })),
  listMedia: vi.fn(async () => []),
};
const messaging = { listMessages: vi.fn(), send: vi.fn(), edit: vi.fn(), remove: vi.fn(), setReaction: vi.fn(), setPinned: vi.fn(), search: vi.fn(async () => []), typing: vi.fn(async () => undefined) };
vi.mock('@/services/container', () => ({
  services: () => ({
    files, messaging,
    communities: { markRead: async () => undefined },
    identity: { me: async () => null, getUsers: async () => [] },
    servers: { capabilities: async () => ({ features: ['messages', 'files'] }) },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { AttachmentList } = await import('./Attachments');
const { ChatView } = await import('./ChatView');
const { MediaView } = await import('@/features/channels/ChannelViews');

const att = (id: string, kind: Attachment['kind'], name: string): Attachment => ({ id: `${A}|${id}`, name, sizeBytes: 2048, kind, url: `/api/v1/files/${id}` });
const wrap = (ui: React.ReactNode) => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider>{ui}</Tooltip.Provider></QueryClientProvider>);
const msg = (id: string, attachments: Attachment[] = []): Message => ({
  id: `${A}|${id}`, channelId: CH, authorId: null, body: '', markup: 'markdown', createdAt: '2026-12-11T10:00:00Z', editedAt: null,
  replyToId: null, threadReplyCount: 0, pinned: false, reactions: [], attachments, embeds: [],
});

beforeEach(() => {
  vi.clearAllMocks();
  useUi.setState({ toasts: [] });
  URL.createObjectURL = vi.fn(() => 'blob:shown');
  URL.revokeObjectURL = vi.fn();
  messaging.listMessages.mockResolvedValue({ items: [], nextCursor: null });
});

describe('attachments in messages', () => {
  it('shows an image from the downloaded file, and frees it when it goes away', async () => {
    const view = wrap(<AttachmentList attachments={[att('f1', 'image', 'hangar.png')]} />);
    const img = await screen.findByRole('img', { name: 'hangar.png' });
    expect(img.getAttribute('src')).toBe('blob:shown');
    expect(files.download).toHaveBeenCalledWith(`${A}|f1`);
    view.unmount();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:shown');
  });

  it('offers other files as a download, fetched only when asked', async () => {
    wrap(<AttachmentList attachments={[att('f2', 'file', 'loadout.pdf')]} />);
    const button = screen.getByRole('button', { name: /Download loadout\.pdf/ });
    expect(files.download).not.toHaveBeenCalled();
    fireEvent.click(button);
    await waitFor(() => expect(files.download).toHaveBeenCalledWith(`${A}|f2`));
  });
});

describe('attaching files in chat', () => {
  const channel = { id: CH, name: 'lobby', type: 'text', communityId: `${A}|k1` } as Channel;
  const pick = (name: string) => fireEvent.change(screen.getByLabelText('Choose files to attach'), { target: { files: [new File(['x'], name, { type: 'image/png' })] } });

  it('uploads at once and sends the files with an empty message', async () => {
    files.upload.mockResolvedValue(att('f1', 'image', 'shot.png'));
    messaging.send.mockResolvedValue(msg('m1'));
    wrap(<ChatView channel={channel} />);
    pick('shot.png');
    expect(await screen.findByText('shot.png')).toBeTruthy();
    expect(files.upload).toHaveBeenCalledWith(CH, expect.any(File));
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(messaging.send).toHaveBeenCalledWith(CH, '', expect.objectContaining({ attachmentIds: [`${A}|f1`] })));
    await waitFor(() => expect(screen.queryByText('shot.png')).toBeNull());
  });

  it('shows the server refusal for a file that is too big and keeps the draft', async () => {
    files.upload.mockRejectedValue(new ApiError('file_too_large', 'Files can be at most 25 MiB here.', 413));
    wrap(<ChatView channel={channel} />);
    await screen.findByText('No messages yet');
    fireEvent.change(screen.getByLabelText('Message lobby'), { target: { value: 'look at this' } });
    pick('huge.png');
    await waitFor(() => expect(useUi.getState().toasts.map((t) => t.text)).toContain('huge.png: Files can be at most 25 MiB here.'));
    expect((screen.getByLabelText('Message lobby') as HTMLTextAreaElement).value).toBe('look at this');
  });
});

describe('media gallery', () => {
  const channel = { id: CH, name: 'screenshots', type: 'media', communityId: `${A}|k1` } as Channel;

  it('lists the gallery and posts uploads as a message', async () => {
    files.listMedia.mockResolvedValue([{ ...att('f1', 'image', 'dock.png'), messageId: `${A}|m1`, authorId: null, createdAt: '2026-12-11T10:00:00Z' }] as never);
    files.upload.mockResolvedValue(att('f9', 'image', 'new.png'));
    messaging.send.mockResolvedValue(msg('m9'));
    wrap(<MediaView channel={channel} />);
    expect(await screen.findByRole('img', { name: 'dock.png' })).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Choose images or videos to upload'), { target: { files: [new File(['x'], 'new.png', { type: 'image/png' })] } });
    await waitFor(() => expect(messaging.send).toHaveBeenCalledWith(CH, '', { attachmentIds: [`${A}|f9`] }));
  });
});
