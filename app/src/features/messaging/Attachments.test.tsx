import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Attachment, Channel, Message } from '@/types/models';
import { ApiError } from '@/services/http/client';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const CH = `${A}|c1`;
const files = {
  upload: vi.fn(), download: vi.fn(async (_id: string) => new Blob(['img'], { type: 'image/png' })),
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
const { ChannelBody } = await import('@/features/channels/ChannelPanel');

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
  it('never shows or links a downloaded "image" whose bytes are not a picture', async () => {
    files.download.mockResolvedValueOnce(new Blob(['<h1>hi</h1>'], { type: 'text/html' }));
    wrap(<AttachmentList attachments={[att('f6', 'image', 'trap.png')]} />);
    expect(await screen.findByRole('button', { name: /Download trap\.png/ })).toBeTruthy();
    expect(screen.queryByRole('img')).toBeNull();
    expect(screen.queryByRole('link')).toBeNull();
  });

  it("opens a message's image in the in-app viewer, stepping through that message's images", async () => {
    const open = vi.spyOn(window, 'open');
    wrap(<AttachmentList attachments={[att('f1', 'image', 'a.png'), att('f2', 'file', 'notes.txt'), att('f3', 'image', 'b.png')]} from={{ authorId: null, createdAt: '2026-12-11T10:00:00Z' }} />);
    fireEvent.click(await screen.findByRole('button', { name: 'View a.png' }));
    const viewer = await screen.findByRole('dialog', { name: 'a.png' });
    expect(within(viewer).getByText('1 of 2')).toBeTruthy();
    fireEvent.click(within(viewer).getByRole('button', { name: 'Next' }));
    expect(await screen.findByRole('dialog', { name: 'b.png' })).toBeTruthy();
    expect(document.querySelector('a[target="_blank"]')).toBeNull();
    expect(open).not.toHaveBeenCalled();
  });

  it('fetches a video only when asked to play it', async () => {
    files.download.mockResolvedValueOnce(new Blob(['v'], { type: 'video/mp4' }));
    wrap(<AttachmentList attachments={[att('f7', 'video', 'clip.mp4')]} />);
    const play = screen.getByRole('button', { name: /Play clip\.mp4/ });
    expect(files.download).not.toHaveBeenCalled();
    fireEvent.click(play);
    await waitFor(() => expect(files.download).toHaveBeenCalledWith(`${A}|f7`));
    expect(await screen.findByLabelText('clip.mp4')).toBeTruthy();
  });

  it('fetches an image only once it scrolls into view', async () => {
    const seen: ((entries: { isIntersecting: boolean }[]) => void)[] = [];
    vi.stubGlobal('IntersectionObserver', class { constructor(cb: (e: { isIntersecting: boolean }[]) => void) { seen.push(cb); } observe() {} disconnect() {} });
    try {
      wrap(<AttachmentList attachments={[att('f8', 'image', 'far.png')]} />);
      await new Promise((r) => setTimeout(r, 20));
      expect(files.download).not.toHaveBeenCalled();
      act(() => seen.forEach((cb) => cb([{ isIntersecting: true }])));
      await waitFor(() => expect(files.download).toHaveBeenCalledWith(`${A}|f8`));
    } finally { vi.unstubAllGlobals(); }
  });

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

  it('does not send on Enter while a file is still uploading', async () => {
    let finish: (a: Attachment) => void = () => undefined;
    files.upload.mockImplementation(() => new Promise((r) => { finish = r; }));
    messaging.send.mockResolvedValue(msg('m1'));
    wrap(<ChatView channel={channel} />);
    await screen.findByText('No messages yet');
    fireEvent.change(screen.getByLabelText('Message lobby'), { target: { value: 'see file' } });
    pick('shot.png');
    fireEvent.keyDown(screen.getByLabelText('Message lobby'), { key: 'Enter' });
    expect(messaging.send).not.toHaveBeenCalled();
    act(() => finish(att('f1', 'image', 'shot.png')));
    expect(await screen.findByText('shot.png')).toBeTruthy();
  });

  it('starts fresh in another channel: files picked for one never go to the next', async () => {
    files.upload.mockResolvedValue(att('f1', 'image', 'shot.png'));
    const other = { ...channel, id: `${A}|c2`, name: 'ops' } as Channel;
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const tree = (c: Channel) => <QueryClientProvider client={client}><Tooltip.Provider><ChannelBody channel={c} panel={{} as never} /></Tooltip.Provider></QueryClientProvider>;
    const view = render(tree(channel));
    await screen.findByText('No messages yet');
    pick('shot.png');
    expect(await screen.findByText('shot.png')).toBeTruthy();
    view.rerender(tree(other));
    await screen.findByLabelText('Message ops');
    expect(screen.queryByText('shot.png')).toBeNull();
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

  const gallery = () => {
    const item = (id: string, kind: 'image' | 'video', name: string) => ({ ...att(id, kind, name), messageId: `${A}|m${id}`, authorId: null, createdAt: '2026-12-11T10:00:00Z' });
    files.listMedia.mockResolvedValue([item('f1', 'image', 'dock.png'), item('f2', 'video', 'landing.mp4'), item('f3', 'image', 'hangar.png')] as never);
    files.download.mockImplementation(async (id: string) => new Blob(['x'], { type: id.endsWith('f2') ? 'video/mp4' : 'image/png' }));
  };

  it('opens an image in an expanded view in the app, never a new browser tab', async () => {
    gallery();
    const open = vi.spyOn(window, 'open');
    wrap(<MediaView channel={channel} />);
    fireEvent.click(await screen.findByRole('button', { name: 'View dock.png' }));
    const viewer = await screen.findByRole('dialog', { name: 'dock.png' });
    expect(within(viewer).getByRole('img', { name: 'dock.png' })).toBeTruthy();
    expect(within(viewer).getByText('1 of 3')).toBeTruthy();
    expect(document.querySelector('a[target="_blank"]')).toBeNull();
    expect(open).not.toHaveBeenCalled();
  });

  it('steps through the gallery with the arrows and keys, and closes with Escape', async () => {
    gallery();
    wrap(<MediaView channel={channel} />);
    fireEvent.click(await screen.findByRole('button', { name: 'View dock.png' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Next' }));
    expect(await screen.findByRole('dialog', { name: 'landing.mp4' })).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'ArrowRight' });
    expect(await screen.findByRole('dialog', { name: 'hangar.png' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Next' })).toBeNull();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'ArrowLeft' });
    expect(await screen.findByRole('dialog', { name: 'landing.mp4' })).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('plays a video in the expanded view', async () => {
    gallery();
    wrap(<MediaView channel={channel} />);
    fireEvent.click(await screen.findByRole('button', { name: /Play landing\.mp4/ }));
    const viewer = await screen.findByRole('dialog', { name: 'landing.mp4' });
    await waitFor(() => expect(viewer.querySelector('video[aria-label="landing.mp4"]')).toBeTruthy());
  });
});
