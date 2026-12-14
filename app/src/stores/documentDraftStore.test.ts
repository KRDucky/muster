import { beforeEach, describe, expect, it } from 'vitest';
import { hasUnsavedDocuments, resolveDocumentSource, useDocumentDrafts } from './documentDraftStore';

const server = { markdown: '# Comms', revision: 14 };
const draft = (markdown: string, baseRevision: number) => ({ markdown, baseRevision, updatedAt: '' });

describe('unsaved document guard', () => {
  beforeEach(() => useDocumentDrafts.setState({ drafts: {} }));

  it('shows server content when there is no draft', () => {
    expect(resolveDocumentSource(server, undefined)).toEqual({ kind: 'server', markdown: '# Comms', revision: 14 });
  });
  it('restores a draft based on the current revision', () => {
    expect(resolveDocumentSource(server, draft('# Comms\n\nedit', 14))).toMatchObject({ kind: 'draft', markdown: '# Comms\n\nedit' });
  });
  it('raises a conflict instead of overwriting when the server moved on', () => {
    expect(resolveDocumentSource({ markdown: '# Newer', revision: 15 }, draft('# Mine', 14))).toEqual({ kind: 'conflict', markdown: '# Mine', revision: 14, serverRevision: 15 });
  });
  it('treats a draft identical to the server as saved', () => {
    expect(resolveDocumentSource(server, draft('# Comms', 12)).kind).toBe('server');
  });
  it('tracks unsaved documents until saved or discarded', () => {
    const s = useDocumentDrafts.getState();
    s.setDraft('comms', 'x', 14);
    s.setDraft('sop-hlz', 'y', 3);
    expect(hasUnsavedDocuments()).toBe(true);
    s.clearDraft('comms');
    expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual(['sop-hlz']);
    useDocumentDrafts.getState().clearDraft('sop-hlz');
    expect(hasUnsavedDocuments()).toBe(false);
  });
  it('keeps drafts for the same page id on two servers apart', () => {
    const s = useDocumentDrafts.getState();
    s.setDraft('https://a.example|x', 'from A', 1);
    s.setDraft('https://b.example|x', 'from B', 7);
    const { drafts } = useDocumentDrafts.getState();
    expect(drafts['https://a.example|x']).toMatchObject({ markdown: 'from A', baseRevision: 1 });
    expect(drafts['https://b.example|x']).toMatchObject({ markdown: 'from B', baseRevision: 7 });
    s.clearDraft('https://a.example|x');
    expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual(['https://b.example|x']);
  });
  it('does not hold the window open for a draft that matches the text it started from', () => {
    useDocumentDrafts.getState().setDraft('https://a.example|d1', '# Same', 3, '# Same');
    expect(hasUnsavedDocuments()).toBe(false);
    useDocumentDrafts.getState().setDraft('https://a.example|d1', '# Changed', 3, '# Same');
    expect(hasUnsavedDocuments()).toBe(true);
  });
  it("drops a server's drafts, page drafts included, and keeps the others", () => {
    const s = useDocumentDrafts.getState();
    s.setDraft('https://a.example|d1', 'a', 1);
    s.setDraft('page:https://a.example|r1', 'a', 1);
    s.setDraft('https://b.example|d1', 'b', 1);
    s.dropServer('https://a.example');
    expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual(['https://b.example|d1']);
  });
});
