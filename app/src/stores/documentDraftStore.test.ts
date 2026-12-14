import { beforeEach, describe, expect, it } from 'vitest';
import { draftKey, hasUnsavedDocuments, resolveDocumentSource, useDocumentDrafts } from './documentDraftStore';

/** Signed in on every server as the draft's own author. */
const anyone = (owner: string) => owner;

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
    s.setDraft(draftKey('u1', 'comms'), 'x', 14);
    s.setDraft(draftKey('u1', 'sop-hlz'), 'y', 3);
    expect(hasUnsavedDocuments(anyone)).toBe(true);
    s.clearDraft(draftKey('u1', 'comms'));
    expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual([draftKey('u1', 'sop-hlz')]);
    useDocumentDrafts.getState().clearDraft(draftKey('u1', 'sop-hlz'));
    expect(hasUnsavedDocuments(anyone)).toBe(false);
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
    useDocumentDrafts.getState().setDraft(draftKey('https://a.example|u1', 'https://a.example|d1'), '# Same', 3, '# Same');
    expect(hasUnsavedDocuments(anyone)).toBe(false);
    useDocumentDrafts.getState().setDraft(draftKey('https://a.example|u1', 'https://a.example|d1'), '# Changed', 3, '# Same');
    expect(hasUnsavedDocuments(anyone)).toBe(true);
  });
  it('keeps each account its own drafts: another account never counts them', () => {
    const alice = 'https://a.example|u1';
    const bob = 'https://a.example|u2';
    useDocumentDrafts.getState().setDraft(draftKey(alice, 'https://a.example|d1'), 'hers', 3, 'old');
    useDocumentDrafts.getState().setDraft(draftKey(bob, 'https://a.example|d1'), 'his', 3, 'old');
    expect(useDocumentDrafts.getState().drafts[draftKey(alice, 'https://a.example|d1')]?.markdown).toBe('hers');
    expect(hasUnsavedDocuments(() => 'https://a.example|u9')).toBe(false);
    expect(hasUnsavedDocuments(() => bob)).toBe(true);
  });
  it("drops a deleted page's drafts for every account, and only that page's", () => {
    const s = useDocumentDrafts.getState();
    s.setDraft(draftKey('https://a.example|u1', 'https://a.example|d1'), 'a', 1);
    s.setDraft(draftKey('https://a.example|u2', 'https://a.example|d1'), 'b', 1);
    s.setDraft(draftKey('https://a.example|u1', 'https://a.example|d10'), 'c', 1);
    s.dropDoc('https://a.example|d1');
    expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual([draftKey('https://a.example|u1', 'https://a.example|d10')]);
  });
  it('a draft from before drafts had owners goes to the first account that opens its page, once', () => {
    const doc = 'https://a.example|d1';
    useDocumentDrafts.setState({ drafts: { [doc]: { markdown: 'old work', baseRevision: 2, updatedAt: '' } } });
    useDocumentDrafts.getState().adopt('https://a.example|u1', doc);
    useDocumentDrafts.getState().adopt('https://a.example|u2', doc);
    expect(useDocumentDrafts.getState().drafts).toEqual({ [draftKey('https://a.example|u1', doc)]: { markdown: 'old work', baseRevision: 2, updatedAt: '' } });
  });
  it('deleting a page drops its draft from before drafts had owners too', () => {
    useDocumentDrafts.setState({ drafts: { 'https://a.example|d1': { markdown: 'old', baseRevision: 2, updatedAt: '' } } });
    useDocumentDrafts.getState().dropDoc('https://a.example|d1');
    expect(useDocumentDrafts.getState().drafts).toEqual({});
  });
  it('counts unsaved text from before drafts had owners', () => {
    useDocumentDrafts.setState({ drafts: { 'https://a.example|d1': { markdown: 'old work', baseRevision: 2, updatedAt: '' } } });
    expect(hasUnsavedDocuments(() => 'https://a.example|u1')).toBe(true);
  });
  it("counts a draft when it can't tell who is signed in on its server: better a needless warning than lost work", () => {
    useDocumentDrafts.getState().setDraft(draftKey('https://a.example|u1', 'https://a.example|d1'), 'mine', 2, 'old');
    expect(hasUnsavedDocuments(() => undefined)).toBe(true);
  });
  it('keeps an older draft from before owners when I already have one, and offers it once mine is saved or discarded', () => {
    const doc = 'https://a.example|d1';
    const mine = draftKey('https://a.example|u1', doc);
    useDocumentDrafts.setState({ drafts: { [doc]: { markdown: 'old work', baseRevision: 1, updatedAt: '' } } });
    useDocumentDrafts.getState().setDraft(mine, 'new work', 2);
    useDocumentDrafts.getState().adopt('https://a.example|u1', doc);
    expect(useDocumentDrafts.getState().drafts[mine]?.markdown).toBe('new work');
    useDocumentDrafts.getState().clearDraft(mine);
    expect(useDocumentDrafts.getState().drafts).toEqual({ [mine]: { markdown: 'old work', baseRevision: 1, updatedAt: '' } });
  });
});
