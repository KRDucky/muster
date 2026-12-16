import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, DocumentNode } from '@/types/models';
import { useUi } from '@/stores/uiStore';
import { draftKey, useDocumentDrafts } from '@/stores/documentDraftStore';

const A = 'https://a.example';
const D = `${A}|d1`;
const node = (id: string, extra: Partial<DocumentNode> = {}): DocumentNode => ({
  id: `${A}|${id}`, spaceId: D, parentId: null, title: id, status: 'published', revision: 2, position: 0, updatedAt: '2026-12-10T00:00:00Z', publishedAt: '2026-12-09T00:00:00Z', ...extra,
});
const tree = [node('Handbook'), node('Comms', { parentId: `${A}|Handbook` }), node('Radio', { parentId: `${A}|Comms` }), node('Orphan', { parentId: `${A}|hidden-draft` })];
let perms: string[] = [];
let pages = tree;
const documents = {
  listTree: vi.fn(async () => pages),
  getContent: vi.fn(async (id: string) => ({ id, markdown: `# ${id.split('|')[1]} text`, revision: 2 })),
  createDocument: vi.fn(async (_c: string, input: { title: string }) => node('New', { title: input.title, status: 'draft' })),
  updateDocument: vi.fn(async (id: string) => node(id.split('|')[1]!)),
  publish: vi.fn(async (id: string) => node(id.split('|')[1]!)),
  deleteDocument: vi.fn(async () => undefined),
  save: vi.fn(),
  listRevisions: vi.fn(async () => []),
  listComments: vi.fn(async () => []),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    documents,
    communities: { getMyPermissions: async () => perms, listMyCommunities: async () => [], getChannels: async () => [] },
    identity: { me: async () => ({ id: `${A}|u1` }), getUsers: async () => [] },
    servers: { list: async () => [], state: () => 'authenticated' },
  }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const { DocumentChannelView } = await import('./DocumentPanels');
const channel = { id: D, name: 'wiki', type: 'documents', communityId: `${A}|k1` } as Channel;
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><DocumentChannelView channel={channel} /></Tooltip.Provider></QueryClientProvider>);
const select = (id: string) => useUi.setState({ selectedDocument: { id: `${A}|${id}`, channelId: D } });

beforeEach(() => { vi.clearAllMocks(); perms = []; pages = tree; select('Comms'); vi.spyOn(window, 'confirm').mockReturnValue(true); });

describe('documents channel', () => {
  it('shows a reader the page and the tree, with nothing to edit', async () => {
    show();
    // The first render here is cold and waits on four queries (me, permissions, tree, page): 1 s flakes under load.
    expect(await screen.findByRole('heading', { name: 'Comms text' }, { timeout: 5000 })).toBeTruthy();
    const nav = screen.getByRole('navigation', { name: 'Documents' });
    expect(within(nav).getByText('Orphan')).toBeTruthy();
    for (const name of ['New page', 'Save', 'Publish', 'Rename', 'Move', 'Delete']) expect(screen.queryByRole('button', { name })).toBeNull();
  });

  it("shows a page whose parent can't be seen at the top level", async () => {
    show();
    const orphan = await screen.findByRole('button', { name: /Orphan/ });
    expect(orphan.closest('[data-depth]')?.getAttribute('data-depth')).toBe('0');
  });

  it('lets an editor create a page under another and opens it', async () => {
    perms = ['documents.edit'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'New page' }));
    fireEvent.change(screen.getByLabelText('Title'), { target: { value: 'Callsigns' } });
    fireEvent.change(screen.getByLabelText('Under'), { target: { value: `${A}|Comms` } });
    fireEvent.click(screen.getByRole('button', { name: 'Create page' }));
    await waitFor(() => expect(documents.createDocument).toHaveBeenCalledWith(D, { title: 'Callsigns', parentId: `${A}|Comms` }));
    await waitFor(() => expect(useUi.getState().selectedDocument?.id).toBe(`${A}|New`));
  });

  it('refuses a title over 120 characters before sending', async () => {
    perms = ['*'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'New page' }));
    fireEvent.change(screen.getByLabelText('Title'), { target: { value: 'x'.repeat(121) } });
    fireEvent.click(screen.getByRole('button', { name: 'Create page' }));
    expect(await screen.findByText('At most 120 characters')).toBeTruthy();
    expect(documents.createDocument).not.toHaveBeenCalled();
  });

  it('moves a page, never under itself or a page below it', async () => {
    perms = ['documents.edit'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Move' }));
    const options = [...(screen.getByLabelText('Move under') as HTMLSelectElement).options].map((o) => o.textContent);
    expect(options).toEqual(['Top level', 'Handbook', 'Orphan']);
    fireEvent.change(screen.getByLabelText('Move under'), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: 'Move page' }));
    await waitFor(() => expect(documents.updateDocument).toHaveBeenCalledWith(`${A}|Comms`, { parentId: null }));
  });

  it('moves a page up and down among its siblings', async () => {
    perms = ['documents.edit'];
    pages = [node('Handbook'), node('Zeta', { position: 1 }), ...tree.slice(1)];
    select('Zeta');
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Move Zeta up' }, { timeout: 5000 }));
    await waitFor(() => expect(documents.updateDocument).toHaveBeenCalledWith(`${A}|Handbook`, { position: 1 }));
    expect(documents.updateDocument).toHaveBeenCalledWith(`${A}|Zeta`, { position: 0 });
    expect(documents.updateDocument).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('button', { name: 'Move Zeta down' })).toBeNull();
  });

  it('holds the arrows until a move is saved', async () => {
    perms = ['documents.edit'];
    pages = [node('Handbook'), node('Zeta', { position: 1 }), node('Mid', { position: 2 }), ...tree.slice(1)];
    select('Zeta');
    let finish = () => {};
    documents.updateDocument.mockImplementationOnce((id: string) => new Promise((done) => { finish = () => done(node(id.split('|')[1]!)); }));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Move Zeta up' }, { timeout: 5000 }));
    expect((screen.getByRole('button', { name: 'Move Zeta down' }) as HTMLButtonElement).disabled).toBe(true);
    finish();
    await waitFor(() => expect((screen.getByRole('button', { name: 'Move Zeta down' }) as HTMLButtonElement).disabled).toBe(false));
  });

  it('offers no move up for the first page, and nothing to a reader', async () => {
    perms = ['documents.edit'];
    pages = [node('Handbook'), node('Zeta', { position: 1 }), ...tree.slice(1)];
    select('Handbook');
    const { unmount } = show();
    expect(await screen.findByRole('button', { name: 'Move Handbook down' }, { timeout: 5000 })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Move Handbook up' })).toBeNull();
    unmount();
    perms = [];
    show();
    expect(await screen.findByRole('heading', { name: 'Handbook text' }, { timeout: 5000 })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /^Move Handbook/ })).toBeNull();
  });

  it('lists the pages to move or create under by title, whatever their order', async () => {
    perms = ['documents.edit'];
    pages = [node('Zeta'), node('Alpha', { position: 1 }), ...tree.slice(1)];
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Move' }, { timeout: 5000 }));
    const options = [...(screen.getByLabelText('Move under') as HTMLSelectElement).options].map((o) => o.textContent);
    expect(options).toEqual(['Top level', 'Alpha', 'Orphan', 'Zeta']);
  });

  it('renames, unpublishes and deletes after asking', async () => {
    perms = ['documents.edit'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Rename' }));
    fireEvent.change(screen.getByLabelText('New title'), { target: { value: 'Comms plan' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save title' }));
    await waitFor(() => expect(documents.updateDocument).toHaveBeenCalledWith(`${A}|Comms`, { title: 'Comms plan' }));
    fireEvent.click(screen.getByRole('button', { name: 'Unpublish' }));
    await waitFor(() => expect(documents.updateDocument).toHaveBeenCalledWith(`${A}|Comms`, { status: 'draft' }));
    fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
    expect(window.confirm).toHaveBeenCalledWith(expect.stringContaining('and the pages below it'));
    await waitFor(() => expect(documents.deleteDocument).toHaveBeenCalledWith(`${A}|Comms`));
  });

  it("drops the deleted pages' unsaved drafts, and only theirs", async () => {
    perms = ['documents.edit'];
    const draft = { markdown: 'x', baseRevision: 2, updatedAt: '' };
    const bob = `${A}|u2`;
    useDocumentDrafts.setState({ drafts: { [draftKey(`${A}|u1`, `${A}|Comms`)]: draft, [draftKey(bob, `${A}|Comms`)]: draft, [draftKey(`${A}|u1`, `${A}|Radio`)]: draft, [draftKey(`${A}|u1`, `${A}|Handbook`)]: draft } });
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(documents.deleteDocument).toHaveBeenCalled());
    await waitFor(() => expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual([draftKey(`${A}|u1`, `${A}|Handbook`)]));
  });
});

describe('document side card', () => {
  it('switches the side card between outline, comments, revisions and related', async () => {
    useUi.setState({ selectedDocument: { id: `${A}|Handbook`, channelId: D } });
    show();
    const press = async (name: string) => { fireEvent.click(await screen.findByRole('button', { name })); return screen.getByRole('complementary', { name }); };
    expect(within(await press('Outline')).getByRole('navigation', { name: 'Table of contents' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Outline' }).getAttribute('aria-pressed')).toBe('true');
    expect(within(await press('Related')).getByRole('region', { name: 'Links from this page' })).toBeTruthy();
    expect(await press('Revisions')).toBeTruthy();
    expect(await press('Comments')).toBeTruthy();
    expect(screen.queryByRole('complementary', { name: 'Outline' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Comments' }));
    expect(screen.queryByRole('complementary')).toBeNull();
  });

  it('following a Related link opens that page and keeps the Related card open', async () => {
    documents.getContent.mockImplementation(async (id: string) => ({ id, markdown: id.endsWith('Handbook') ? '# Handbook text\n\nSee [Radio](doc:Radio).' : `# ${id.split('|')[1]} text`, revision: 2 }));
    select('Handbook');
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Related' }));
    // A link names a page by its id on its own server; the page is found in this channel.
    fireEvent.click(await within(screen.getByRole('complementary', { name: 'Related' })).findByRole('button', { name: 'Radio' }));
    await waitFor(() => expect(useUi.getState().selectedDocument?.id).toBe(`${A}|Radio`));
    expect(await screen.findByRole('heading', { name: 'Radio text' })).toBeTruthy();
    expect(screen.getByRole('complementary', { name: 'Related' })).toBeTruthy();
  });

  it('comment on selection quotes only text selected in the page, and keeps the quote when nothing is selected', async () => {
    show();
    const heading = await screen.findByRole('heading', { name: 'Comms text' });
    const selectIn = (el: Node) => { const r = document.createRange(); r.selectNodeContents(el); const sel = window.getSelection()!; sel.removeAllRanges(); sel.addRange(r); };
    const comment = () => { const b = screen.getByRole('button', { name: 'Comment on selection' }); fireEvent.mouseDown(b); fireEvent.click(b); };
    selectIn(heading);
    comment();
    expect(await screen.findByText('On “Comms text”')).toBeTruthy();
    window.getSelection()!.removeAllRanges();
    comment();
    expect(screen.getByText('On “Comms text”')).toBeTruthy();
    selectIn(within(screen.getByRole('complementary', { name: 'Comments' })).getByText('On “Comms text”'));
    comment();
    expect(screen.getByText('On “Comms text”')).toBeTruthy();
  });

  it('makes the page it falls back to the selection', async () => {
    useUi.setState({ selectedDocument: null });
    show();
    expect(await screen.findByRole('heading', { name: 'Handbook text' })).toBeTruthy();
    await waitFor(() => expect(useUi.getState().selectedDocument).toEqual({ id: `${A}|Handbook`, channelId: D }));
  });

  it('comment on selection quotes the text selected in the Markdown source', async () => {
    perms = ['documents.edit'];
    documents.getContent.mockImplementation(async (id: string) => ({ id, markdown: 'Use the radio nets.', revision: 2 }));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
    const source = await screen.findByLabelText('Markdown source') as HTMLTextAreaElement;
    await waitFor(() => expect(source.value).toBe('Use the radio nets.'));
    source.focus();
    source.setSelectionRange(8, 18);
    const b = screen.getByRole('button', { name: 'Comment on selection' });
    fireEvent.mouseDown(b);
    fireEvent.click(b);
    expect(await screen.findByText('On “radio nets”')).toBeTruthy();
  });

  it('counts a title without its surrounding spaces', async () => {
    perms = ['documents.edit'];
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'New page' }));
    fireEvent.change(screen.getByLabelText(/^Title/), { target: { value: `  ${'t'.repeat(120)}  ` } });
    fireEvent.click(screen.getByRole('button', { name: 'Create page' }));
    await waitFor(() => expect(documents.createDocument).toHaveBeenCalled());
  });
});
