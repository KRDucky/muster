import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, ChannelPage } from '@/types/models';
import { ApiError } from '@/services/http/client';
import { draftKey, useDocumentDrafts } from '@/stores/documentDraftStore';

const A = 'https://a.example';
const R = `${A}|r1`;
const BOB = `${A}|u2`;
const ME = `${A}|u1`;
let me = ME;
let perms: string[] = [];
const rules = (extra: Partial<ChannelPage> = {}): ChannelPage => ({ channelId: R, markdown: '# Rules\n\n1. Be kind', revision: 3, updatedAt: '2026-12-10T00:00:00Z', acceptedRevision: null, ...extra });
const pages = {
  getPage: vi.fn(async (): Promise<ChannelPage> => rules()),
  savePage: vi.fn(async (_c: string, markdown: string) => rules({ markdown, revision: 4 })),
  acceptRules: vi.fn(async () => undefined),
  listAcceptances: vi.fn(async () => [{ userId: BOB, revision: 2, acceptedAt: '2026-12-09T00:00:00Z' }]),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    pages,
    communities: { getMyPermissions: async () => perms },
    identity: { me: () => (me === 'never' ? new Promise(() => undefined) : Promise.resolve({ id: me })), getUsers: async () => [{ id: BOB, displayName: 'Bob' }] },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { PageView } = await import('./PageView');
const tree = (id: string, type: 'rules' | 'welcome' = 'rules') => <QueryClientProvider client={client}><Tooltip.Provider>
  <PageView channel={{ id, name: type, type, communityId: `${A}|k1` } as Channel} />
</Tooltip.Provider></QueryClientProvider>;
let client = new QueryClient();
const show = (type: 'rules' | 'welcome' = 'rules') => render(tree(R, type));

beforeEach(() => { vi.clearAllMocks(); me = ME; perms = []; pages.getPage.mockResolvedValue(rules()); client = new QueryClient({ defaultOptions: { queries: { retry: false } } }); useDocumentDrafts.setState({ drafts: {} }); vi.spyOn(window, 'confirm').mockReturnValue(false); });

describe('welcome and rules pages', () => {
  it("shows the server's page, and says when it was never written", async () => {
    show();
    expect(await screen.findByRole('heading', { name: 'Rules' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Edit page' })).toBeNull();
    pages.getPage.mockResolvedValue({ channelId: `${A}|w1`, markdown: '', revision: 0, updatedAt: null });
    render(tree(`${A}|w1`, 'welcome'));
    expect(await screen.findByText('Nothing here yet')).toBeTruthy();
  });

  it('accepts the rules at the revision shown', async () => {
    pages.acceptRules.mockImplementationOnce(async () => { pages.getPage.mockResolvedValue(rules({ acceptedRevision: 3 })); });
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'I have read and accept the rules' }));
    await waitFor(() => expect(pages.acceptRules).toHaveBeenCalledWith(R, 3));
    expect(await screen.findByText(/You accepted these rules/)).toBeTruthy();
  });

  it('asks again after the rules changed', async () => {
    pages.getPage.mockResolvedValue(rules({ acceptedRevision: 2 }));
    show();
    expect(await screen.findByText('The rules changed since you accepted them.')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'I have read and accept the rules' })).toBeTruthy();
  });

  it('lets a manager edit the page on the revision they read, keeping their text on a conflict', async () => {
    perms = ['channels.manage'];
    pages.savePage.mockRejectedValueOnce(new ApiError('revision_conflict', 'Changed', 409));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit page' }));
    fireEvent.change(screen.getByLabelText('Page text'), { target: { value: '# Rules\n\n1. Be kinder' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save page' }));
    expect(await screen.findByText(/Someone changed this page; your text is kept/)).toBeTruthy();
    expect((screen.getByLabelText('Page text') as HTMLTextAreaElement).value).toBe('# Rules\n\n1. Be kinder');
    expect(pages.savePage).toHaveBeenCalledWith(R, '# Rules\n\n1. Be kinder', 3);
  });

  it('shows a manager who accepted which revision', async () => {
    perms = ['*'];
    show();
    const list = await screen.findByRole('list', { name: 'Who accepted' });
    expect(await within(list).findByText(/Bob/)).toBeTruthy();
    expect(within(list).getByText(/revision 2 · before the latest/)).toBeTruthy();
  });

  it("never carries one channel's edit into another", async () => {
    perms = ['channels.manage'];
    const view = show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit page' }));
    fireEvent.change(screen.getByLabelText('Page text'), { target: { value: 'Text for A' } });
    pages.getPage.mockResolvedValue({ channelId: `${A}|w2`, markdown: '# Welcome B', revision: 1, updatedAt: null });
    view.rerender(tree(`${A}|w2`, 'welcome'));
    expect(await screen.findByRole('heading', { name: 'Welcome B' })).toBeTruthy();
    expect(screen.queryByLabelText('Page text')).toBeNull();
  });

  it('keeps no draft until the text changes, and none once it is changed back', async () => {
    perms = ['channels.manage'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit page' }));
    const box = screen.getByLabelText('Page text') as HTMLTextAreaElement;
    expect(box.value).toBe('# Rules\n\n1. Be kind');
    expect(useDocumentDrafts.getState().drafts).toEqual({});
    fireEvent.change(box, { target: { value: 'New rules' } });
    expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual([draftKey(ME, `page:${R}`)]);
    fireEvent.change(box, { target: { value: '# Rules\n\n1. Be kind' } });
    expect(useDocumentDrafts.getState().drafts).toEqual({});
    expect(screen.getByLabelText('Page text')).toBeTruthy();
  });

  it("does not open another account's unsaved page edit", async () => {
    perms = ['channels.manage'];
    useDocumentDrafts.getState().setDraft(draftKey(ME, `page:${R}`), "Alice's rules", 3, 'old');
    me = BOB;
    show();
    expect(await screen.findByRole('button', { name: 'Edit page' })).toBeTruthy();
    expect(screen.queryByLabelText('Page text')).toBeNull();
  });

  it('offers Edit page only once I am known, so nothing typed is lost', async () => {
    perms = ['channels.manage'];
    me = 'never';
    show();
    expect(await screen.findByRole('heading', { name: 'Rules' })).toBeTruthy();
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.queryByRole('button', { name: 'Edit page' })).toBeNull();
  });

  it('closes the editor while I am not known, instead of dropping what I type', async () => {
    perms = ['channels.manage'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit page' }));
    expect(screen.getByLabelText('Page text')).toBeTruthy();
    me = 'never';
    await act(async () => { void client.resetQueries({ queryKey: ['me', A] }); });
    await waitFor(() => expect(screen.queryByLabelText('Page text')).toBeNull());
  });

  it('offers a page edit from before the update; Open it edits it as mine on the revision it was written against', async () => {
    perms = ['channels.manage'];
    useDocumentDrafts.setState({ drafts: { [`page:${R}`]: { markdown: 'Old rules work', baseRevision: 1, updatedAt: '' } } });
    show();
    expect(await screen.findByText("There's an unsaved draft of this page from before the update.")).toBeTruthy();
    expect(screen.queryByLabelText('Page text')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Open it' }));
    expect(((await screen.findByLabelText('Page text')) as HTMLTextAreaElement).value).toBe('Old rules work');
    expect(useDocumentDrafts.getState().drafts).toEqual({ [draftKey(ME, `page:${R}`)]: expect.objectContaining({ markdown: 'Old rules work', baseRevision: 1 }) });
    expect(screen.queryByText("There's an unsaved draft of this page from before the update.")).toBeNull();
    // Saving goes through the server's revision check, so the page's later edits are never overwritten unseen.
    fireEvent.click(screen.getByRole('button', { name: 'Save page' }));
    await waitFor(() => expect(pages.savePage).toHaveBeenCalledWith(R, 'Old rules work', 1));
  });

  it('drops a page edit from before the update only when I choose Discard it', async () => {
    perms = ['channels.manage'];
    useDocumentDrafts.setState({ drafts: { [`page:${R}`]: { markdown: 'Old rules work', baseRevision: 1, updatedAt: '' } } });
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Discard it' }));
    expect(useDocumentDrafts.getState().drafts).toEqual({});
    expect(screen.queryByText("There's an unsaved draft of this page from before the update.")).toBeNull();
  });

  it('keeps an unsaved page edit across a remount, and asks before Cancel drops it', async () => {
    perms = ['channels.manage'];
    const view = show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit page' }));
    fireEvent.change(screen.getByLabelText('Page text'), { target: { value: 'Half-written rules' } });
    view.unmount();
    show();
    expect(((await screen.findByLabelText('Page text')) as HTMLTextAreaElement).value).toBe('Half-written rules');
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(window.confirm).toHaveBeenCalled();
    expect((screen.getByLabelText('Page text') as HTMLTextAreaElement).value).toBe('Half-written rules');
  });

  it('shows the other version after a conflict without dropping mine', async () => {
    perms = ['channels.manage'];
    pages.savePage.mockRejectedValueOnce(new ApiError('revision_conflict', 'Changed', 409));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit page' }));
    fireEvent.change(screen.getByLabelText('Page text'), { target: { value: 'Mine' } });
    pages.getPage.mockResolvedValue(rules({ markdown: 'Their rules', revision: 4 }));
    fireEvent.click(screen.getByRole('button', { name: 'Save page' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Show their version' }));
    expect(await screen.findByText('Their rules')).toBeTruthy();
    expect((screen.getByLabelText('Page text') as HTMLTextAreaElement).value).toBe('Mine');
    // My draft now builds on their revision, text and number together.
    expect(useDocumentDrafts.getState().drafts[draftKey(ME, `page:${R}`)]).toMatchObject({ markdown: 'Mine', baseRevision: 4, base: 'Their rules' });
  });
});
