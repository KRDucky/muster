import { describe, expect, it } from 'vitest';
import { ApiError } from '@/services/http/client';
import { createMockServices } from './mockServices';

describe('mock documents', () => {
  it('keeps pages in the order editors set, new ones at the bottom of their level', async () => {
    const { documents } = createMockServices();
    const a = await documents.createDocument('ops-docs', { title: 'A' });
    const b = await documents.createDocument('ops-docs', { title: 'B' });
    const c = await documents.createDocument('ops-docs', { title: 'C' });
    const top = async () => (await documents.listTree('ops-docs')).filter((n) => n.parentId === null).map((n) => n.title);
    expect(await top()).toEqual(['Operations Handbook', 'A', 'B', 'C']);
    await documents.updateDocument(c.id, { position: 0 });
    await documents.updateDocument('ops-handbook', { position: 1 });
    await documents.updateDocument(a.id, { position: 2 });
    await documents.updateDocument(b.id, { position: 3 });
    expect(await top()).toEqual(['C', 'Operations Handbook', 'A', 'B']);
    const moved = await documents.updateDocument(a.id, { parentId: 'ops-handbook' });
    expect(moved.position).toBe(2);
  });

  it('keeps revisions from what was saved, and refuses a stale save like the server', async () => {
    const { documents } = createMockServices();
    const start = await documents.getContent('sop-hlz');
    expect((await documents.listRevisions('sop-hlz')).map((r) => r.revision)).toEqual([start.revision]);
    const saved = await documents.save('sop-hlz', '# SOP\n\nv2', start.revision, 'Second pass');
    expect(saved.revision).toBe(start.revision + 1);
    const revisions = await documents.listRevisions('sop-hlz');
    expect(revisions.map((r) => [r.revision, r.note])).toEqual([[start.revision + 1, 'Second pass'], [start.revision, '']]);
    expect((await documents.getRevision('sop-hlz', start.revision)).markdown).toBe(start.markdown);
    const stale = documents.save('sop-hlz', 'late', start.revision);
    await expect(stale).rejects.toBeInstanceOf(ApiError);
    await expect(stale).rejects.toMatchObject({ code: 'revision_conflict', status: 409 });
    const restored = await documents.restoreRevision('sop-hlz', start.revision);
    expect(restored).toMatchObject({ markdown: start.markdown, revision: start.revision + 2 });
  });

  it('keeps each page its own comments, and an edit keeps the quote', async () => {
    const { documents } = createMockServices();
    const made = await documents.addComment('sop-hlz', 'Draft.', 'Needs more');
    expect(await documents.listComments('ops-handbook')).toEqual([]);
    const edited = await documents.editComment(made.id, 'Needs much more');
    expect(edited).toMatchObject({ anchor: 'Draft.', body: 'Needs much more' });
    expect((await documents.listComments('sop-hlz')).map((c) => c.body)).toEqual(['Needs much more']);
    await documents.deleteComment(made.id);
    expect(await documents.listComments('sop-hlz')).toEqual([]);
  });

  it('counts channel page revisions and refuses a stale save', async () => {
    const { pages } = createMockServices();
    const page = await pages.getPage('welcome');
    const saved = await pages.savePage('welcome', '# Hi', page.revision);
    expect(saved.revision).toBe(page.revision + 1);
    expect((await pages.getPage('welcome')).revision).toBe(page.revision + 1);
    await expect(pages.savePage('welcome', '# Late', page.revision)).rejects.toMatchObject({ code: 'revision_conflict', status: 409 });
  });
});
