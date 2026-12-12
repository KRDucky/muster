import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DocumentNode } from '@/types/models';
import { ApiError } from '@/services/http/client';
import { useDocumentDrafts } from '@/stores/documentDraftStore';

const A = 'https://a.example';
const DOC = `${A}|p1`;
const node: DocumentNode = { id: DOC, spaceId: `${A}|d1`, parentId: null, title: 'Comms', status: 'draft', revision: 2, updatedAt: '2026-12-10T00:00:00Z', publishedAt: null };
const documents = {
  getContent: vi.fn(async () => ({ id: DOC, markdown: 'Old text', revision: 2 })),
  save: vi.fn(async (_id: string, markdown: string) => ({ id: DOC, markdown, revision: 3 })),
  publish: vi.fn(async () => ({ ...node, status: 'published' as const })),
  listTree: vi.fn(async () => [node]),
};
vi.mock('@/services/container', () => ({ services: () => ({ documents }), desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }) }));
const { DocumentEditor } = await import('./DocumentPanels');
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><DocumentEditor docId={DOC} node={node} /></Tooltip.Provider></QueryClientProvider>);
const type = async (text: string) => {
  fireEvent.click(await screen.findByRole('button', { name: 'Markdown' }));
  const source = await screen.findByLabelText('Markdown source');
  await waitFor(() => expect((source as HTMLTextAreaElement).value).toBe('Old text'));
  fireEvent.change(source, { target: { value: text } });
};

beforeEach(() => { vi.clearAllMocks(); useDocumentDrafts.setState({ drafts: {} }); documents.getContent.mockResolvedValue({ id: DOC, markdown: 'Old text', revision: 2 }); });

describe('document editor', () => {
  it('saves on the revision it started from, with a note, and clears the draft', async () => {
    show();
    await type('New text');
    fireEvent.change(screen.getByLabelText('Note for this revision'), { target: { value: 'Fixed nets' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(documents.save).toHaveBeenCalledWith(DOC, 'New text', 2, 'Fixed nets'));
    await waitFor(() => expect(useDocumentDrafts.getState().drafts[DOC]).toBeUndefined());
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
    expect(useDocumentDrafts.getState().drafts[DOC]?.markdown).toBe('Mine');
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
});
