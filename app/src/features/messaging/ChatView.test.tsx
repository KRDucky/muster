import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, Message, User } from '@/types/models';
import { ApiError } from '@/services/http/client';
import { useUi } from '@/stores/uiStore';
import { useTyping } from '@/stores/typingStore';
import { useSettings } from '@/stores/settingsStore';

const CH = 'https://a.example|c1';
const messaging = {
  listMessages: vi.fn(), send: vi.fn(), edit: vi.fn(), remove: vi.fn(), setReaction: vi.fn(), setPinned: vi.fn(),
  search: vi.fn(async () => [] as Message[]), typing: vi.fn(async () => undefined),
};
const markRead = vi.fn(async () => undefined);
let serverState = 'authenticated';
const upload = vi.fn();
const people: User[] = [
  { id: 'https://a.example|u1', handle: 'alice', instanceHost: 'a.example', displayName: 'Alice', presence: 'online', activity: null },
  { id: 'https://a.example|u2', handle: 'bob', instanceHost: 'a.example', displayName: 'Bob', presence: 'online', activity: null },
];
vi.mock('@/services/container', () => ({
  services: () => ({
    messaging,
    communities: { markRead },
    servers: { state: () => serverState },
    files: { upload },
    identity: { me: async () => people[0], getUsers: async (ids: string[]) => people.filter((u) => ids.includes(u.id)) },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { ChatView } = await import('./ChatView');

const channel = { id: CH, name: 'lobby', type: 'text' } as Channel;
const msg = (id: string, extra: Partial<Message> = {}): Message => ({
  id: `https://a.example|${id}`, channelId: CH, authorId: 'https://a.example|u2', body: `body ${id}`, markup: 'markdown',
  createdAt: '2026-12-11T10:00:00Z', editedAt: null, replyToId: null, threadReplyCount: 0, pinned: false, reactions: [], attachments: [], embeds: [], ...extra,
});
const page = (items: Message[], nextCursor: string | null = null) => ({ items, nextCursor });

function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><Tooltip.Provider><ChatView channel={channel} /></Tooltip.Provider></QueryClientProvider>);
  return client;
}

describe('chat', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    serverState = 'authenticated';
    useUi.setState({ toasts: [] });
    useTyping.setState({ byChannel: {} });
    messaging.listMessages.mockResolvedValue(page([msg('m1')]));
  });

  it('names webhook and deleted authors', async () => {
    messaging.listMessages.mockResolvedValue(page([msg('m2', { authorId: null, authorName: 'CI bot' }), msg('m1', { authorId: null })]));
    show();
    expect(await screen.findByText('CI bot')).toBeTruthy();
    expect(screen.getByText('Deleted account')).toBeTruthy();
  });

  it('loads older messages', async () => {
    messaging.listMessages.mockImplementation(async (_c: string, cursor?: string) => (cursor === 'c2' ? page([msg('m0')]) : page([msg('m1')], 'c2')));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Load older messages' }));
    expect(await screen.findByText('body m0')).toBeTruthy();
    expect(messaging.listMessages).toHaveBeenLastCalledWith(CH, 'c2');
  });

  it('keeps the messages when loading older ones fails, and says so', async () => {
    messaging.listMessages.mockImplementation(async (_c: string, cursor?: string) => {
      if (cursor) throw new Error('Server unavailable');
      return page([msg('m1')], 'c2');
    });
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Load older messages' }));
    expect((await screen.findByRole('alert')).textContent).toContain('Server unavailable');
    expect(screen.getByText('body m1')).toBeTruthy();
    expect(screen.queryByText('Could not load this')).toBeNull();
  });

  it('uses one idempotency key for every try of one message, and a new one for the next', async () => {
    messaging.send.mockRejectedValueOnce(new TypeError('Failed to fetch')).mockResolvedValue(msg('m5'));
    show();
    const box = await screen.findByRole('textbox', { name: 'Message lobby' });
    fireEvent.change(box, { target: { value: 'hello' } });
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(messaging.send).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(useUi.getState().toasts).toHaveLength(1));
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(messaging.send).toHaveBeenCalledTimes(2));
    await waitFor(() => expect((box as HTMLTextAreaElement).value).toBe(''));
    fireEvent.change(box, { target: { value: 'next one' } });
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(messaging.send).toHaveBeenCalledTimes(3));
    const keys = messaging.send.mock.calls.map((c) => (c[2] as { idempotencyKey?: string }).idempotencyKey);
    expect(keys[0]).toBeTruthy();
    expect(keys[1]).toBe(keys[0]);
    expect(keys[2]).not.toBe(keys[0]);
  });

  it('counts characters as the server does, and will not send past the limit', async () => {
    show();
    const box = await screen.findByRole('textbox', { name: 'Message lobby' });
    // 4000 emoji are 8000 UTF-16 units but 4000 characters: still sendable.
    fireEvent.change(box, { target: { value: '😀'.repeat(4000) } });
    expect(screen.getByText('4000/4000')).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Send' }) as HTMLButtonElement).disabled).toBe(false);
    fireEvent.change(box, { target: { value: '😀'.repeat(4001) } });
    expect(screen.getByText('4001/4000')).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Send' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.keyDown(box, { key: 'Enter' });
    await new Promise((r) => setTimeout(r, 20));
    expect(messaging.send).not.toHaveBeenCalled();
  });

  it('attaches at most 10 files, counting uploads still running', async () => {
    const pending: ((v: unknown) => void)[] = [];
    upload.mockImplementation((_c: string, f: File) => new Promise((resolve) => { pending.push(() => resolve({ id: `https://a.example|${f.name}`, name: f.name, sizeBytes: 1, kind: 'file', url: '' })); }));
    const client = show();
    client.setQueryData(['storage', 'https://a.example|k1'], { usedBytes: 0, quotaBytes: 1, maxUploadBytes: 1 });
    const picker = await screen.findByLabelText('Choose files to attach');
    const files = (from: number) => Array.from({ length: 6 }, (_, i) => new File(['x'], `f${from + i}`));
    fireEvent.change(picker, { target: { files: files(0) } });
    fireEvent.change(picker, { target: { files: files(6) } });
    expect(upload).toHaveBeenCalledTimes(10);
    expect(useUi.getState().toasts.map((t) => t.text)).toContain('At most 10 files go with one message.');
    await act(async () => { pending.forEach((done) => done(undefined)); });
    // What was uploaded now counts against the storage quota.
    await waitFor(() => expect(client.getQueryState(['storage', 'https://a.example|k1'])?.isInvalidated).toBe(true));
  });

  it("keeps the draft and shows the server's reason when sending fails", async () => {
    messaging.send.mockRejectedValue(new ApiError('validation_failed', 'Message is too long.'));
    show();
    const box = await screen.findByRole('textbox', { name: 'Message lobby' });
    fireEvent.change(box, { target: { value: 'hello there' } });
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(useUi.getState().toasts.map((t) => t.text)).toContain('Message is too long.'));
    expect((box as HTMLTextAreaElement).value).toBe('hello there');
  });

  it('removes my reaction instead of adding it again', async () => {
    messaging.listMessages.mockResolvedValue(page([msg('m1', { reactions: [{ emoji: '🔥', count: 2, byMe: true }] })]));
    messaging.setReaction.mockResolvedValue(msg('m1'));
    show();
    fireEvent.click(await screen.findByRole('button', { name: '🔥 2' }));
    expect(messaging.setReaction).toHaveBeenCalledWith(msg('m1').id, '🔥', false);
  });

  it('searches on the server', async () => {
    messaging.search.mockResolvedValue([msg('m7', { body: 'ops tonight' })]);
    show();
    await screen.findByText('body m1');
    fireEvent.click(screen.getByRole('button', { name: 'Search messages' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Search messages' }), { target: { value: 'ops' } });
    expect(await screen.findByText('ops tonight')).toBeTruthy();
    expect(messaging.search).toHaveBeenCalledWith(CH, 'ops');
    expect(screen.queryByText('body m1')).toBeNull();
  });

  it('says who is typing', async () => {
    show();
    await screen.findByText('body m1');
    act(() => useTyping.getState().started(CH, 'https://a.example|u2'));
    expect(await screen.findByText('Bob is typing…')).toBeTruthy();
  });

  it('drops an expired typing indicator, so the chat stops re-checking every second', async () => {
    show();
    await screen.findByText('body m1');
    act(() => useTyping.getState().started(CH, 'https://a.example|u2', Date.now() - 9_500));
    expect(await screen.findByText('Bob is typing…')).toBeTruthy();
    await waitFor(() => expect(screen.queryByText('Bob is typing…')).toBeNull(), { timeout: 2_000 });
    expect(useTyping.getState().byChannel).toEqual({});
  });

  it('says I am typing while I write a message, but not while I edit one', async () => {
    messaging.listMessages.mockResolvedValue(page([msg('m1', { authorId: 'https://a.example|u1', body: 'mine' })]));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit' }));
    const box = screen.getByRole('textbox', { name: 'Message lobby' });
    fireEvent.change(box, { target: { value: 'mine, fixed' } });
    expect(messaging.typing).not.toHaveBeenCalled();
    fireEvent.keyDown(box, { key: 'Escape' });
    fireEvent.change(box, { target: { value: 'something new' } });
    expect(messaging.typing).toHaveBeenCalledWith(CH);
  });

  it('marks the channel read when a new message arrives', async () => {
    const client = show();
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    messaging.listMessages.mockResolvedValue(page([msg('m2'), msg('m1')]));
    await act(() => client.invalidateQueries());
    await screen.findByText('body m2');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(2), { timeout: 2000 }); // the second read waits out the 1 s throttle
    expect(markRead).toHaveBeenLastCalledWith(CH);
  });

  it('marks a busy channel read at most once a second, and still marks the last message', async () => {
    const client = show();
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    for (const id of ['m2', 'm3', 'm4']) {
      messaging.listMessages.mockResolvedValue(page([msg(id), msg('m1')]));
      await act(() => client.invalidateQueries());
      await screen.findByText(`body ${id}`);
    }
    expect(markRead).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(2), { timeout: 2000 });
    await new Promise((r) => setTimeout(r, 1100));
    expect(markRead).toHaveBeenCalledTimes(2);
  });

  it('sends a waiting read when I leave the channel', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const view = render(<QueryClientProvider client={client}><Tooltip.Provider><ChatView channel={channel} /></Tooltip.Provider></QueryClientProvider>);
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    messaging.listMessages.mockResolvedValue(page([msg('m2'), msg('m1')]));
    await act(() => client.invalidateQueries());
    await screen.findByText('body m2');
    expect(markRead).toHaveBeenCalledTimes(1);
    view.unmount();
    expect(markRead).toHaveBeenCalledTimes(2);
  });

  it('sends a waiting read when I leave the channel while the tab is hidden', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const view = render(<QueryClientProvider client={client}><Tooltip.Provider><ChatView channel={channel} /></Tooltip.Provider></QueryClientProvider>);
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    messaging.listMessages.mockResolvedValue(page([msg('m2'), msg('m1')]));
    await act(() => client.invalidateQueries());
    await screen.findByText('body m2');
    const state = vi.spyOn(document, 'visibilityState', 'get');
    state.mockReturnValue('hidden');
    try {
      await new Promise((r) => setTimeout(r, 1200));
      expect(markRead).toHaveBeenCalledTimes(1);
      view.unmount();
      expect(markRead).toHaveBeenCalledTimes(2);
    } finally { state.mockRestore(); }
  });

  it('sends no waiting read when I leave while hidden after a message I never saw arrived', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const view = render(<QueryClientProvider client={client}><Tooltip.Provider><ChatView channel={channel} /></Tooltip.Provider></QueryClientProvider>);
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    messaging.listMessages.mockResolvedValue(page([msg('m2'), msg('m1')]));
    await act(() => client.invalidateQueries());
    await screen.findByText('body m2');
    const state = vi.spyOn(document, 'visibilityState', 'get');
    state.mockReturnValue('hidden');
    try {
      messaging.listMessages.mockResolvedValue(page([msg('m3'), msg('m2'), msg('m1')]));
      await act(() => client.invalidateQueries());
      await screen.findByText('body m3');
      view.unmount();
      expect(markRead).toHaveBeenCalledTimes(1);
    } finally { state.mockRestore(); }
  });

  it('sends no waiting read when I leave because I signed out', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const view = render(<QueryClientProvider client={client}><Tooltip.Provider><ChatView channel={channel} /></Tooltip.Provider></QueryClientProvider>);
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    messaging.listMessages.mockResolvedValue(page([msg('m2'), msg('m1')]));
    await act(() => client.invalidateQueries());
    await screen.findByText('body m2');
    serverState = 'signed-out';
    view.unmount();
    expect(markRead).toHaveBeenCalledTimes(1);
  });

  it('forgets a read it skipped on leaving because I signed out, so leaving another channel later never sends it', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const at = (c: Channel) => <QueryClientProvider client={client}><Tooltip.Provider><ChatView channel={c} /></Tooltip.Provider></QueryClientProvider>;
    const view = render(at(channel));
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    messaging.listMessages.mockResolvedValue(page([msg('m2'), msg('m1')]));
    await act(() => client.invalidateQueries());
    await screen.findByText('body m2');
    serverState = 'signed-out';
    messaging.listMessages.mockResolvedValue(page([]));
    view.rerender(at({ ...channel, id: 'https://a.example|c2', name: 'other' }));
    serverState = 'authenticated';
    await act(async () => { await new Promise((r) => setTimeout(r, 0)); });
    view.unmount();
    expect(markRead.mock.calls.filter((c: unknown[]) => c[0] === CH)).toHaveLength(1);
  });

  it('does not mark messages read that arrived while the tab went hidden, until it is seen again', async () => {
    const client = show();
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    messaging.listMessages.mockResolvedValue(page([msg('m2'), msg('m1')]));
    await act(() => client.invalidateQueries());
    await screen.findByText('body m2');
    const state = vi.spyOn(document, 'visibilityState', 'get');
    state.mockReturnValue('hidden');
    await new Promise((r) => setTimeout(r, 1200));
    expect(markRead).toHaveBeenCalledTimes(1);
    state.mockReturnValue('visible');
    act(() => { document.dispatchEvent(new Event('visibilitychange')); });
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(2));
    state.mockRestore();
  });

  it('marks the channel read again when the tab comes back into view', async () => {
    show();
    await screen.findByText('body m1');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(1));
    const state = vi.spyOn(document, 'visibilityState', 'get');
    state.mockReturnValue('hidden');
    act(() => { document.dispatchEvent(new Event('visibilitychange')); });
    expect(markRead).toHaveBeenCalledTimes(1);
    state.mockReturnValue('visible');
    act(() => { document.dispatchEvent(new Event('visibilitychange')); });
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(2), { timeout: 2000 }); // the second read waits out the 1 s throttle
    state.mockRestore();
  });

  it("says once when the channel can't be marked read, not on every new message", async () => {
    markRead.mockRejectedValue(new Error('Server unavailable'));
    const client = show();
    await waitFor(() => expect(useUi.getState().toasts.map((t) => t.text)).toEqual(["Couldn't mark #lobby as read: Server unavailable"]));
    messaging.listMessages.mockResolvedValue(page([msg('m2'), msg('m1')]));
    await act(() => client.invalidateQueries());
    await screen.findByText('body m2');
    await waitFor(() => expect(markRead).toHaveBeenCalledTimes(2), { timeout: 2000 }); // the second read waits out the 1 s throttle
    expect(useUi.getState().toasts).toHaveLength(1);
    markRead.mockResolvedValue(undefined);
  });

  it("shows the field's reason when the server refuses a field", async () => {
    messaging.send.mockRejectedValue(new ApiError('validation_failed', 'One or more fields are invalid', 400, { body: 'At most 4000 characters, without control characters' }));
    show();
    fireEvent.change(await screen.findByRole('textbox', { name: 'Message lobby' }), { target: { value: 'long' } });
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(useUi.getState().toasts.map((t) => t.text)).toContain('At most 4000 characters, without control characters'));
  });

  it('names the authors of search results that are not loaded', async () => {
    messaging.search.mockResolvedValue([msg('m0', { authorId: 'https://a.example|u1', body: 'old ops note' })]);
    show();
    await screen.findByText('body m1');
    fireEvent.click(screen.getByRole('button', { name: 'Search messages' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Search messages' }), { target: { value: 'ops' } });
    await screen.findByText('old ops note');
    expect(await screen.findByText('Alice')).toBeTruthy();
  });

  it('searches once the text stops changing', async () => {
    show();
    await screen.findByText('body m1');
    fireEvent.click(screen.getByRole('button', { name: 'Search messages' }));
    const box = screen.getByRole('textbox', { name: 'Search messages' });
    for (const value of ['o', 'op', 'ops']) fireEvent.change(box, { target: { value } });
    await waitFor(() => expect(messaging.search).toHaveBeenCalled());
    await new Promise((r) => setTimeout(r, 400));
    expect(messaging.search.mock.calls).toEqual([[CH, 'ops']]);
  });
});

describe('message layout', () => {
  // Newest first, as the server pages them; shown oldest first.
  const run = [msg('m3', { body: 'third', authorId: 'https://a.example|u1' }), msg('m2', { body: 'second' }), msg('m1', { body: 'first' })];
  const avatarOf = (article: HTMLElement) => article.querySelector<HTMLElement>('.mu-avatar');
  beforeEach(() => { messaging.listMessages.mockResolvedValue(page(run)); });

  it('cozy: a small avatar beside the name and time, the run packed beneath', async () => {
    useSettings.setState({ compactConversations: false });
    show();
    await screen.findByText('Alice');
    const articles = screen.getAllByRole('article');
    expect(articles.map((a) => a.dataset.layout)).toEqual(['cozy', 'cozy', 'cozy']);
    expect(avatarOf(articles[0]!)?.style.width).toBe('24px');
    expect(avatarOf(articles[1]!)).toBeNull();
    expect(screen.getAllByText('Bob')).toHaveLength(1);
  });

  it('compact: a tiny avatar and the name on the first line, time on the right, the run beneath', async () => {
    useSettings.setState({ compactConversations: true });
    show();
    await screen.findByText('Alice');
    const articles = screen.getAllByRole('article');
    expect(articles.map((a) => a.dataset.layout)).toEqual(['compact', 'compact', 'compact']);
    expect(avatarOf(articles[0]!)?.style.width).toBe('16px');
    expect(avatarOf(articles[1]!)).toBeNull();
    // The name once per run, as in cozy: Bob's two messages, then Alice.
    expect(screen.getAllByText('Bob')).toHaveLength(1);
    expect(screen.getAllByText('Alice')).toHaveLength(1);
    const head = articles[0]!.querySelector('.mu-msg-line')!;
    expect(head.firstElementChild?.classList.contains('mu-avatar')).toBe(true);
    expect(head.textContent).toMatch(/Bob.*first/);
    expect(head.lastElementChild?.tagName).toBe('TIME');
  });
});
