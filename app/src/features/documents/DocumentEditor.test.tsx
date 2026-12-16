import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DocumentNode } from '@/types/models';
import { ApiError } from '@/services/http/client';
import { qk } from '@/hooks/queries';
import { act } from '@testing-library/react';
import { useLayoutEffect } from 'react';
import { draftKey, hasUnsavedDocuments, useDocumentDrafts } from '@/stores/documentDraftStore';

const A = 'https://a.example';
const DOC = `${A}|p1`;
const ME = `${A}|u1`;
let me = ME;
const MINE = () => draftKey(ME, DOC);
const mine = () => ME;
const node: DocumentNode = { id: DOC, spaceId: `${A}|d1`, parentId: null, title: 'Comms', status: 'draft', revision: 2, position: 0, updatedAt: '2026-12-10T00:00:00Z', publishedAt: null };
const documents = {
  getContent: vi.fn(async (_id: string) => ({ id: DOC, markdown: 'Old text', revision: 2 })),
  save: vi.fn(async (_id: string, markdown: string) => ({ id: DOC, markdown, revision: 3 })),
  publish: vi.fn(async () => ({ ...node, status: 'published' as const })),
  listTree: vi.fn(async () => [node]),
  listRevisions: vi.fn(async () => []),
};
vi.mock('@/services/container', () => ({ services: () => ({ documents, identity: { me: () => (me === 'never' ? new Promise(() => undefined) : Promise.resolve({ id: me })) } }), desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }) }));
const { DocumentEditor } = await import('./DocumentEditor');
const show = (client = new QueryClient({ defaultOptions: { queries: { retry: false } } })) => render(<QueryClientProvider client={client}><Tooltip.Provider><DocumentEditor docId={DOC} node={node} /></Tooltip.Provider></QueryClientProvider>);
const type = async (text: string) => {
  fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
  const source = await screen.findByLabelText('Markdown source');
  await waitFor(() => expect((source as HTMLTextAreaElement).value).toBe('Old text'));
  fireEvent.change(source, { target: { value: text } });
};

beforeEach(() => { vi.clearAllMocks(); me = ME; useDocumentDrafts.setState({ drafts: {} }); documents.getContent.mockResolvedValue({ id: DOC, markdown: 'Old text', revision: 2 }); });

describe('document editor', () => {
  it('saves on the revision it started from, with a note, and clears the draft', async () => {
    show();
    await type('New text');
    fireEvent.change(screen.getByLabelText('Note for this revision'), { target: { value: 'Fixed nets' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(documents.save).toHaveBeenCalledWith(DOC, 'New text', 2, 'Fixed nets'));
    await waitFor(() => expect(useDocumentDrafts.getState().drafts[MINE()]).toBeUndefined());
  });

  it('does not hold the window open once my text is back to the saved text', async () => {
    show();
    await type('New text');
    expect(hasUnsavedDocuments(mine)).toBe(true);
    fireEvent.change(screen.getByLabelText('Markdown source'), { target: { value: 'Old text' } });
    expect(hasUnsavedDocuments(mine)).toBe(false);
    expect(screen.queryByText('Unsaved changes')).toBeNull();
    expect((screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('brings back my draft after I sign out and in again', async () => {
    useDocumentDrafts.getState().setDraft(MINE(), 'My unsaved text', 2, 'Old text');
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe('My unsaved text'));
  });

  it("never shows, saves or counts another account's draft", async () => {
    useDocumentDrafts.getState().setDraft(MINE(), "Alice's unsaved text", 2, 'Old text');
    me = `${A}|u2`;
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe('Old text'));
    expect(screen.queryByText('Unsaved changes')).toBeNull();
    expect(hasUnsavedDocuments(() => me)).toBe(false);
  });

  it("shows the new account's text when the account changes with the document open", async () => {
    useDocumentDrafts.getState().setDraft(MINE(), "Alice's text", 2, 'Old text');
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    show(client);
    fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe("Alice's text"));
    act(() => client.setQueryData(qk.me(A), { id: `${A}|u2` }));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe('Old text'));
  });

  it('shows none of my draft once I am no longer known, in any view', async () => {
    useDocumentDrafts.getState().setDraft(MINE(), "Alice's text", 2, 'Old text');
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    show(client);
    fireEvent.click(await screen.findByRole('button', { name: 'Split preview' }));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe("Alice's text"));
    me = 'never';
    await act(async () => { void client.resetQueries({ queryKey: qk.me(A) }); });
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe(''));
    expect(screen.queryByText(/Alice's text/)).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Rich text' }));
    expect(screen.getByLabelText('Document editor').textContent).not.toContain("Alice's text");
  });

  it('clears my draft from the rich view once I am no longer known', async () => {
    useDocumentDrafts.getState().setDraft(MINE(), "Alice's text", 2, 'Old text');
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    show(client);
    await waitFor(() => expect(screen.getByLabelText('Document editor').textContent).toContain("Alice's text"));
    me = 'never';
    await act(async () => { void client.resetQueries({ queryKey: qk.me(A) }); });
    await waitFor(() => expect(screen.getByLabelText('Document editor').getAttribute('contenteditable')).toBe('false'));
    expect(screen.getByLabelText('Document editor').textContent).not.toContain("Alice's text");
  });

  it('cannot be typed in before I am known, so nothing typed is lost', async () => {
    me = 'never';
    show();
    expect((await screen.findByLabelText('Document editor')).getAttribute('contenteditable')).toBe('false');
    fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
    expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).readOnly).toBe(true);
  });

  it('offers no import or formatting before I am known, so nothing inserted is lost', async () => {
    me = 'never';
    const ask = vi.spyOn(window, 'prompt').mockReturnValue('[b]hi[/b]');
    show();
    const imp = (await screen.findByRole('button', { name: 'Import BBCode' })) as HTMLButtonElement;
    expect(imp.disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Bold' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(imp);
    expect(ask).not.toHaveBeenCalled();
    ask.mockRestore();
  });

  it('never shows a draft without an owner from before the update', async () => {
    useDocumentDrafts.setState({ drafts: { [DOC]: { markdown: "Someone's old work", baseRevision: 2, updatedAt: '' } } });
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe('Old text'));
    expect(screen.queryByText(/Someone's old work/)).toBeNull();
    expect(screen.queryByRole('button', { name: 'Open it' })).toBeNull();
    expect(hasUnsavedDocuments(mine)).toBe(false);
  });

  it("a save that finishes after I switch documents leaves the open document's revision and note alone", async () => {
    const OTHER = `${A}|p2`;
    documents.getContent.mockImplementation(async (id: string) => (id === OTHER ? { id: OTHER, markdown: 'Their text', revision: 5 } : { id: DOC, markdown: 'Old text', revision: 2 }));
    let finish: (v: { id: string; markdown: string; revision: number }) => void = () => undefined;
    documents.save.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const at = (docId: string) => <QueryClientProvider client={client}><Tooltip.Provider><DocumentEditor docId={docId} node={{ ...node, id: docId }} /></Tooltip.Provider></QueryClientProvider>;
    const view = render(at(DOC));
    await type('New text');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    view.rerender(at(OTHER));
    const source = () => screen.getByLabelText('Markdown source') as HTMLTextAreaElement;
    await waitFor(() => expect(source().value).toBe('Their text'));
    fireEvent.change(source(), { target: { value: 'Other text' } });
    fireEvent.change(screen.getByLabelText('Note for this revision'), { target: { value: 'My note' } });
    await act(async () => { finish({ id: DOC, markdown: 'New text', revision: 9 }); });
    expect(source().value).toBe('Other text');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(documents.save).toHaveBeenLastCalledWith(OTHER, 'Other text', 5, 'My note'));
  });

  it('a note saved while I was on another document does not come back with my next edit', async () => {
    const OTHER = `${A}|p2`;
    documents.getContent.mockImplementation(async (id: string) => (id === OTHER ? { id: OTHER, markdown: 'Their text', revision: 5 } : { id: DOC, markdown: 'Old text', revision: 2 }));
    let finish: (v: { id: string; markdown: string; revision: number }) => void = () => undefined;
    documents.save.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const at = (docId: string) => <QueryClientProvider client={client}><Tooltip.Provider><DocumentEditor docId={docId} node={{ ...node, id: docId }} /></Tooltip.Provider></QueryClientProvider>;
    const view = render(at(DOC));
    await type('New text');
    fireEvent.change(screen.getByLabelText('Note for this revision'), { target: { value: 'Saved note' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    view.rerender(at(OTHER));
    const source = () => screen.getByLabelText('Markdown source') as HTMLTextAreaElement;
    await waitFor(() => expect(source().value).toBe('Their text'));
    await act(async () => { finish({ id: DOC, markdown: 'New text', revision: 9 }); });
    view.rerender(at(DOC));
    await waitFor(() => expect(source().value).toBe('New text'));
    fireEvent.change(source(), { target: { value: 'Next edit' } });
    expect((screen.getByLabelText('Note for this revision') as HTMLInputElement).value).toBe('');
  });

  it('cannot discard while a save is under way', async () => {
    let finish: (v: { id: string; markdown: string; revision: number }) => void = () => undefined;
    documents.save.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    show();
    await type('New text');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect((screen.getByRole('button', { name: 'Discard' }) as HTMLButtonElement).disabled).toBe(true);
    await act(async () => { finish({ id: DOC, markdown: 'New text', revision: 3 }); });
  });

  it("a save that finishes after the account changed writes nothing the next account could see", async () => {
    let finish: (v: { id: string; markdown: string; revision: number }) => void = () => undefined;
    documents.save.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    show(client);
    await type("Alice's text");
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(documents.save).toHaveBeenCalled());
    act(() => client.setQueryData(qk.me(A), { id: `${A}|u2` }));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe('Old text'));
    await act(async () => { finish({ id: DOC, markdown: "Alice's text", revision: 3 }); });
    expect(client.getQueryData(qk.doc(DOC))).toEqual({ id: DOC, markdown: 'Old text', revision: 2 });
    expect(useDocumentDrafts.getState().drafts[MINE()]).toMatchObject({ markdown: "Alice's text", baseRevision: 2 });
  });

  it('forgets the revision note when I discard my changes or switch documents', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    try {
      const OTHER = `${A}|p2`;
      const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      const at = (docId: string) => <QueryClientProvider client={client}><Tooltip.Provider><DocumentEditor docId={docId} node={{ ...node, id: docId }} /></Tooltip.Provider></QueryClientProvider>;
      const view = render(at(DOC));
      await type('New text');
      const note = () => screen.getByLabelText('Note for this revision') as HTMLInputElement;
      fireEvent.change(note(), { target: { value: 'Old note' } });
      fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
      fireEvent.change(screen.getByLabelText('Markdown source'), { target: { value: 'Again' } });
      expect(note().value).toBe('');
      fireEvent.change(note(), { target: { value: 'Note for p1' } });
      documents.getContent.mockImplementation(async (id: string) => ({ id, markdown: 'Old text', revision: 2 }));
      useDocumentDrafts.getState().setDraft(draftKey(ME, OTHER), 'Other draft', 2, 'Old text');
      view.rerender(at(OTHER));
      await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe('Other draft'));
      expect(note().value).toBe('');
    } finally {
      vi.mocked(window.confirm).mockRestore();
    }
  });

  it('ignores edits after a document switch until the new document is loaded', async () => {
    const OTHER = `${A}|p2`;
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(qk.doc(OTHER), { id: OTHER, markdown: 'Their text', revision: 7 });
    documents.getContent.mockImplementation(async (id: string) => (id === OTHER ? { id: OTHER, markdown: 'Their text', revision: 7 } : { id: DOC, markdown: 'Old text', revision: 2 }));
    // Types the moment the switch is on screen: after React commits it, before the editor's effects load it.
    function TypeOnSwitch({ docId }: { docId: string }) {
      useLayoutEffect(() => {
        if (docId === OTHER) fireEvent.change(screen.getByLabelText('Markdown source'), { target: { value: 'Typed in the gap' } });
      }, [docId]);
      return null;
    }
    const at = (docId: string) => <QueryClientProvider client={client}><Tooltip.Provider><DocumentEditor docId={docId} node={{ ...node, id: docId }} /><TypeOnSwitch docId={docId} /></Tooltip.Provider></QueryClientProvider>;
    const view = render(at(DOC));
    fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe('Old text'));
    view.rerender(at(OTHER));
    await waitFor(() => expect((screen.getByLabelText('Markdown source') as HTMLTextAreaElement).value).toBe('Their text'));
    expect(useDocumentDrafts.getState().drafts[draftKey(ME, OTHER)]).toBeUndefined();
  });

  it('refuses a note over 200 characters before sending', async () => {
    show();
    await type('New text');
    fireEvent.change(screen.getByLabelText('Note for this revision'), { target: { value: 'n'.repeat(201) } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Note: at most 200 characters')).toBeTruthy();
    expect(documents.save).not.toHaveBeenCalled();
  });

  it('keeps my edit and offers a choice when someone saved first', async () => {
    documents.save.mockRejectedValueOnce(new ApiError('revision_conflict', 'Someone saved a newer revision', 409));
    show();
    await type('Mine');
    documents.getContent.mockResolvedValue({ id: DOC, markdown: 'Theirs', revision: 3 });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText(/Someone saved revision 3 while you were editing revision 2/)).toBeTruthy();
    expect(useDocumentDrafts.getState().drafts[MINE()]?.markdown).toBe('Mine');
    expect(screen.getByRole('button', { name: 'Keep my draft' })).toBeTruthy();
  });

  it('publishes after saving', async () => {
    show();
    await type('Ready');
    fireEvent.click(screen.getByRole('button', { name: 'Publish' }));
    await waitFor(() => expect(documents.publish).toHaveBeenCalledWith(DOC));
    expect(documents.save.mock.invocationCallOrder[0]).toBeLessThan(documents.publish.mock.invocationCallOrder[0]!);
  });

  it('will not save more than 100 000 characters', async () => {
    show();
    await type('x'.repeat(100_001));
    expect(screen.getByText('Too long: at most 100 000 characters')).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('refreshes the revisions after a save even when publishing then fails', async () => {
    documents.publish.mockRejectedValueOnce(new ApiError('forbidden', 'You may not publish here', 403));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidate = vi.spyOn(client, 'invalidateQueries');
    show(client);
    await type('Ready');
    fireEvent.click(screen.getByRole('button', { name: 'Publish' }));
    expect(await screen.findByText('You may not publish here')).toBeTruthy();
    expect(invalidate.mock.calls.some(([f]) => JSON.stringify(f?.queryKey) === JSON.stringify(['revisions', DOC]))).toBe(true);
  });

  it('offers no revision note when nothing changed since the last save', async () => {
    show();
    const noteField = await screen.findByLabelText('Note for this revision');
    await waitFor(() => expect(noteField).toBeDisabled());
    expect(noteField).toHaveAccessibleDescription('Nothing changed, so there is no new revision to note.');
    await type('Changed');
    expect(screen.getByLabelText('Note for this revision')).toBeEnabled();
  });

  it('clears the error line once I keep my draft', async () => {
    documents.save.mockRejectedValueOnce(new ApiError('revision_conflict', 'Someone saved a newer revision', 409));
    show();
    await type('Mine');
    documents.getContent.mockResolvedValue({ id: DOC, markdown: 'Theirs', revision: 3 });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Someone saved a newer revision')).toBeTruthy();
    fireEvent.click(await screen.findByRole('button', { name: 'Keep my draft' }));
    expect(screen.queryByText('Someone saved a newer revision')).toBeNull();
  });

  it('counts a note without its surrounding spaces', async () => {
    show();
    await type('New text');
    fireEvent.change(screen.getByLabelText('Note for this revision'), { target: { value: `  ${'n'.repeat(200)}  ` } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(documents.save).toHaveBeenCalledWith(DOC, 'New text', 2, 'n'.repeat(200)));
  });
});
