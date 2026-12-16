import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, DocumentNode } from '@/types/models';
import { useUi } from '@/stores/uiStore';
import { ApiError } from '@/services/http/client';

const A = 'https://a.example';
const D = `${A}|d1`;
const DOC = `${A}|p1`;
const ME = `${A}|u1`;
const BOB = `${A}|u2`;
const node: DocumentNode = { id: DOC, spaceId: D, parentId: null, title: 'Comms', status: 'published', revision: 3, position: 0, updatedAt: '2026-12-10T00:00:00Z', publishedAt: '2026-12-09T00:00:00Z' };
let perms: string[] = [];
const documents = {
  listTree: vi.fn(async () => [node]),
  getContent: vi.fn(async () => ({ id: DOC, markdown: 'Use the radio nets.', revision: 3 })),
  listRevisions: vi.fn(async () => [
    { revision: 3, authorId: BOB, createdAt: '2026-12-10T00:00:00Z', note: 'Typo' },
    { revision: 2, authorId: ME, createdAt: '2026-12-09T00:00:00Z', note: 'First draft' },
  ]),
  getRevision: vi.fn(async (_id: string, revision: number) => ({ revision, authorId: ME, createdAt: '2026-12-09T00:00:00Z', note: 'First draft', markdown: 'Old radio text' })),
  restoreRevision: vi.fn(async () => ({ id: DOC, markdown: 'Old radio text', revision: 4 })),
  listComments: vi.fn(async () => [
    { id: `${A}|c1`, authorId: ME, anchor: '', body: 'My note', createdAt: '2026-12-10T00:00:00Z' },
    { id: `${A}|c2`, authorId: BOB, anchor: 'radio nets', body: 'Which nets?', createdAt: '2026-12-10T01:00:00Z' },
  ]),
  addComment: vi.fn(async () => ({})),
  editComment: vi.fn(async () => ({})),
  deleteComment: vi.fn(async () => undefined),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    documents,
    communities: { getMyPermissions: async () => perms, listMyCommunities: async () => [], getChannels: async () => [] },
    identity: { me: async () => ({ id: ME }), getUsers: async () => [{ id: ME, displayName: 'Alice' }, { id: BOB, displayName: 'Bob' }] },
    servers: { list: async () => [], state: () => 'authenticated' },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { DocumentChannelView } = await import('./DocumentPanels');
const channel = { id: D, name: 'wiki', type: 'documents', communityId: `${A}|k1` } as Channel;
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><DocumentChannelView channel={channel} /></Tooltip.Provider></QueryClientProvider>);
// In a documents channel, history and comments open in the side card beside the page.
const tab = async (name: string) => fireEvent.click(await screen.findByRole('button', { name: new RegExp(`^${name === 'History' ? 'Revisions' : name}`) }));

beforeEach(() => { vi.clearAllMocks(); perms = []; useUi.setState({ selectedDocument: { id: DOC, channelId: D } }); vi.spyOn(window, 'confirm').mockReturnValue(true); });

describe('document history', () => {
  it('lists revisions with their authors and opens one read-only', async () => {
    show();
    await tab('History');
    const list = await screen.findByRole('list', { name: 'Revisions' });
    expect(await within(list).findByText(/Bob/)).toBeTruthy();
    expect(within(list).getByText(/Typo/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Restore revision 2' })).toBeNull();
    fireEvent.click(within(list).getByRole('button', { name: 'View revision 2' }));
    expect(await screen.findByText('Old radio text')).toBeTruthy();
  });

  it('lets an editor restore an older revision after asking', async () => {
    perms = ['documents.edit'];
    show();
    await tab('History');
    fireEvent.click(await screen.findByRole('button', { name: 'Restore revision 2' }));
    expect(window.confirm).toHaveBeenCalled();
    await waitFor(() => expect(documents.restoreRevision).toHaveBeenCalledWith(DOC, 2));
    expect(screen.queryByRole('button', { name: 'Restore revision 3' })).toBeNull();
  });
});

describe('document comments', () => {
  it('quotes the text I selected on the page', async () => {
    show();
    await screen.findByText('Use the radio nets.');
    vi.spyOn(window, 'getSelection').mockReturnValue({ toString: () => 'radio nets', anchorNode: screen.getByText('Use the radio nets.') } as unknown as Selection);
    fireEvent.mouseDown(screen.getByRole('button', { name: 'Comment on selection' }));
    fireEvent.click(screen.getByRole('button', { name: 'Comment on selection' }));
    fireEvent.change(await screen.findByLabelText('Add a comment'), { target: { value: 'Which ones?' } });
    fireEvent.click(screen.getByRole('button', { name: 'Comment' }));
    await waitFor(() => expect(documents.addComment).toHaveBeenCalledWith(DOC, 'radio nets', 'Which ones?'));
  });

  it('comments on the whole page without a quote, refusing more than 2000 characters', async () => {
    show();
    await tab('Comments');
    fireEvent.change(await screen.findByLabelText('Add a comment'), { target: { value: 'c'.repeat(2001) } });
    fireEvent.click(screen.getByRole('button', { name: 'Comment' }));
    expect(await screen.findByText('At most 2000 characters')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Add a comment'), { target: { value: 'Looks good' } });
    fireEvent.click(screen.getByRole('button', { name: 'Comment' }));
    await waitFor(() => expect(documents.addComment).toHaveBeenCalledWith(DOC, '', 'Looks good'));
  });

  it('lets me edit and delete my comment, and an editor delete any', async () => {
    show();
    await tab('Comments');
    const mine = await screen.findByRole('article', { name: 'Comment by Alice' });
    expect(within(await screen.findByRole('article', { name: 'Comment by Bob' })).queryByRole('button', { name: 'Delete' })).toBeNull();
    fireEvent.click(within(mine).getByRole('button', { name: 'Edit' }));
    fireEvent.change(within(mine).getByLabelText('Edit comment'), { target: { value: 'My better note' } });
    fireEvent.click(within(mine).getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(documents.editComment).toHaveBeenCalledWith(`${A}|c1`, 'My better note'));
    fireEvent.click(within(mine).getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(documents.deleteComment).toHaveBeenCalledWith(`${A}|c1`));
  });

  it("shows an editor Delete on others' comments, and the server's refusal", async () => {
    perms = ['documents.edit'];
    documents.addComment.mockRejectedValueOnce(new ApiError('rate_limited', 'Too many comments; wait a minute', 429));
    show();
    await tab('Comments');
    expect(within(await screen.findByRole('article', { name: 'Comment by Bob' })).getByRole('button', { name: 'Delete' })).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Add a comment'), { target: { value: 'Hi' } });
    fireEvent.click(screen.getByRole('button', { name: 'Comment' }));
    expect(await screen.findByText('Too many comments; wait a minute')).toBeTruthy();
  });

  it('quotes a selection spanning lines on one line', async () => {
    show();
    await screen.findByText('Use the radio nets.');
    vi.spyOn(window, 'getSelection').mockReturnValue({ toString: () => 'Comms\n\nUse the   radio\tnets', anchorNode: screen.getByText('Use the radio nets.') } as unknown as Selection);
    fireEvent.mouseDown(screen.getByRole('button', { name: 'Comment on selection' }));
    fireEvent.click(screen.getByRole('button', { name: 'Comment on selection' }));
    fireEvent.change(await screen.findByLabelText('Add a comment'), { target: { value: 'Hm' } });
    fireEvent.click(screen.getByRole('button', { name: 'Comment' }));
    await waitFor(() => expect(documents.addComment).toHaveBeenCalledWith(DOC, 'Comms Use the radio nets', 'Hm'));
  });

  it('counts a comment without its surrounding spaces', async () => {
    show();
    await tab('Comments');
    fireEvent.change(await screen.findByLabelText('Add a comment'), { target: { value: `  ${'c'.repeat(2000)}  ` } });
    fireEvent.click(screen.getByRole('button', { name: 'Comment' }));
    await waitFor(() => expect(documents.addComment).toHaveBeenCalledWith(DOC, '', 'c'.repeat(2000)));
  });
});
