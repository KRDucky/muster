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
});
