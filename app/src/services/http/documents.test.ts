import { describe, expect, it } from 'vitest';
import { createDocuments, createPages } from './documents';
import { fakeApi } from './fakeApi.testutil';
import { tag } from './scopedId';
import { ApiError } from './client';

const A = 'https://a.example';
const B = 'https://b.example';
const node = (id: string, extra: object = {}) => ({
  id, spaceId: 'd1', parentId: null, title: id, status: 'published', revision: 2, updatedAt: '2026-12-10T00:00:00Z', publishedAt: '2026-12-09T00:00:00Z', ...extra,
});

describe('live documents', () => {
  it("lists a channel's tree (a plain list) from its server, tagged", async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /channels/d1/documents': [node('p1'), node('p2', { parentId: 'p1', status: 'draft', publishedAt: null })] } });
    const [p1, p2] = await createDocuments(api).listTree(tag(A, 'd1'));
    expect(calls[0]?.origin).toBe(A);
    expect([p1?.id, p1?.spaceId, p1?.parentId, p1?.revision, p1?.publishedAt]).toEqual([tag(A, 'p1'), tag(A, 'd1'), null, 2, '2026-12-09T00:00:00Z']);
    expect([p2?.parentId, p2?.status, p2?.publishedAt]).toEqual([tag(A, 'p1'), 'draft', null]);
  });

  it('keeps each page its order among its siblings, 0 from a server without one', async () => {
    const { api } = fakeApi({ [A]: { 'GET /channels/d1/documents': [node('p1', { position: 3 }), node('p2')] } });
    const [p1, p2] = await createDocuments(api).listTree(tag(A, 'd1'));
    expect([p1?.position, p2?.position]).toEqual([3, 0]);
  });

  it('sends a new position', async () => {
    const { api, calls } = fakeApi({ [A]: { 'PATCH /documents/p1': node('p1', { position: 2 }) } });
    expect((await createDocuments(api).updateDocument(tag(A, 'p1'), { position: 2 })).position).toBe(2);
    expect(calls[0]).toMatchObject({ method: 'PATCH', path: '/documents/p1', body: { position: 2 } });
  });

  it('reads one document, which names its channel', async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /documents/p1': node('p1') } });
    const doc = await createDocuments(api).getDocument(tag(A, 'p1'));
    expect(doc).toMatchObject({ id: tag(A, 'p1'), spaceId: tag(A, 'd1') });
    expect(calls[0]).toMatchObject({ origin: A, method: 'GET', path: '/documents/p1' });
  });

  it('creates, changes, publishes and deletes documents', async () => {
    const { api, calls } = fakeApi({ [A]: {
      'POST /channels/d1/documents': node('p3', { status: 'draft' }), 'PATCH /documents/p3': node('p3'), 'POST /documents/p3/publish': node('p3'), 'DELETE /documents/p3': null,
    } });
    const docs = createDocuments(api);
    expect((await docs.createDocument(tag(A, 'd1'), { title: 'Comms', parentId: tag(A, 'p1') })).id).toBe(tag(A, 'p3'));
    await docs.updateDocument(tag(A, 'p3'), { title: 'Comms plan', parentId: null, status: 'draft' });
    await docs.publish(tag(A, 'p3'));
    await docs.deleteDocument(tag(A, 'p3'));
    expect(calls.map((c) => [c.method, c.path, c.body])).toEqual([
      ['POST', '/channels/d1/documents', { title: 'Comms', parentId: 'p1' }],
      ['PATCH', '/documents/p3', { title: 'Comms plan', parentId: null, status: 'draft' }],
      ['POST', '/documents/p3/publish', undefined],
      ['DELETE', '/documents/p3', undefined],
    ]);
  });

  it('saves content on a base revision with a note, and passes a conflict on', async () => {
    const { api, calls } = fakeApi({ [A]: { 'GET /documents/p1/content': { id: 'p1', markdown: '# Hi', revision: 2 }, 'PUT /documents/p1/content': { id: 'p1', markdown: '# Hi!', revision: 3 } } });
    const docs = createDocuments(api);
    expect(await docs.getContent(tag(A, 'p1'))).toEqual({ id: tag(A, 'p1'), markdown: '# Hi', revision: 2 });
    expect((await docs.save(tag(A, 'p1'), '# Hi!', 2, 'typo')).revision).toBe(3);
    expect(calls[1]?.body).toEqual({ markdown: '# Hi!', baseRevision: 2, note: 'typo' });
    const conflict = fakeApi({ [A]: { 'PUT /documents/p1/content': new ApiError('revision_conflict', 'Changed', 409) } });
    await expect(createDocuments(conflict.api).save(tag(A, 'p1'), 'x', 1)).rejects.toMatchObject({ code: 'revision_conflict' });
    expect(conflict.calls[0]?.body).toEqual({ markdown: 'x', baseRevision: 1 });
  });

  it('lists every page of revisions, opens and restores one', async () => {
    const rev = (n: number, authorId: string | null) => ({ revision: n, authorId, createdAt: '2026-12-10T00:00:00Z', note: `n${n}` });
    const { api, calls } = fakeApi({ [A]: {
      'GET /documents/p1/revisions': (q: URLSearchParams) => q.get('cursor') ? { items: [rev(1, null)], nextCursor: null } : { items: [rev(2, 'u1')], nextCursor: '2' },
      'GET /documents/p1/revisions/1': { ...rev(1, null), markdown: 'old' },
      'POST /documents/p1/revisions/1/restore': { id: 'p1', markdown: 'old', revision: 3 },
    } });
    const docs = createDocuments(api);
    expect(await docs.listRevisions(tag(A, 'p1'))).toEqual([{ ...rev(2, tag(A, 'u1')) }, { ...rev(1, null) }]);
    expect((await docs.getRevision(tag(A, 'p1'), 1)).markdown).toBe('old');
    expect((await docs.restoreRevision(tag(A, 'p1'), 1)).revision).toBe(3);
    expect(calls.at(-1)?.path).toBe('/documents/p1/revisions/1/restore');
  });

  it('lists every page of comments, adds, edits and deletes them', async () => {
    const c = { id: 'c1', authorId: 'u1', anchor: 'radio', body: 'Which net?', createdAt: '2026-12-10T00:00:00Z' };
    const { api, calls } = fakeApi({ [A]: {
      'GET /documents/p1/comments': (q: URLSearchParams) => q.get('cursor') ? { items: [{ ...c, id: 'c2', authorId: null }], nextCursor: null } : { items: [c], nextCursor: 'c1' }, 'POST /documents/p1/comments': c,
      'PUT /document-comments/c1': { ...c, body: 'Edited' }, 'DELETE /document-comments/c1': null,
    } });
    const docs = createDocuments(api);
    const [c1, c2] = await docs.listComments(tag(A, 'p1'));
    expect([c1?.id, c1?.authorId, c2?.authorId]).toEqual([tag(A, 'c1'), tag(A, 'u1'), null]);
    await docs.addComment(tag(A, 'p1'), 'radio', 'Which net?');
    expect((await docs.editComment(tag(A, 'c1'), 'Edited')).body).toBe('Edited');
    await docs.deleteComment(tag(A, 'c1'));
    expect(calls.slice(2).map((x) => [x.method, x.path, x.body])).toEqual([
      ['POST', '/documents/p1/comments', { anchor: 'radio', body: 'Which net?' }],
      ['PUT', '/document-comments/c1', { body: 'Edited' }],
      ['DELETE', '/document-comments/c1', undefined],
    ]);
  });

  it("lists a blog's published posts, every page", async () => {
    const { api } = fakeApi({ [A]: { 'GET /channels/b1/posts': (q: URLSearchParams) => q.get('cursor') ? { items: [node('old')], nextCursor: null } : { items: [node('new')], nextCursor: 'x' } } });
    expect((await createDocuments(api).listPosts(tag(A, 'b1'))).map((p) => p.id)).toEqual([tag(A, 'new'), tag(A, 'old')]);
  });

  it('refuses an id from another server before asking', async () => {
    const { api, calls } = fakeApi({ [A]: {} });
    await expect(createDocuments(api).editComment('c1', 'x')).rejects.toMatchObject({ code: 'invalid_id' });
    await expect(createDocuments(api).getContent(`${B}`)).rejects.toMatchObject({ code: 'invalid_id' });
    expect(calls).toHaveLength(0);
  });
});

describe('live channel pages', () => {
  it('reads, saves and accepts a rules page and lists who accepted', async () => {
    const { api, calls } = fakeApi({ [A]: {
      'GET /channels/r1/page': { id: 'r1', markdown: '1. Be nice', revision: 2, updatedAt: '2026-12-10T00:00:00Z', acceptedRevision: 1 },
      'PUT /channels/r1/page': { id: 'r1', markdown: '1. Be kind', revision: 3, updatedAt: '2026-12-11T00:00:00Z', acceptedRevision: 1 },
      'POST /channels/r1/page/accept': null,
      'GET /channels/r1/page/acceptances': { items: [{ userId: 'u2', revision: 2, acceptedAt: '2026-12-11T00:00:00Z' }], nextCursor: null },
    } });
    const pages = createPages(api);
    expect(await pages.getPage(tag(A, 'r1'))).toEqual({ channelId: tag(A, 'r1'), markdown: '1. Be nice', revision: 2, updatedAt: '2026-12-10T00:00:00Z', acceptedRevision: 1 });
    expect((await pages.savePage(tag(A, 'r1'), '1. Be kind', 2)).revision).toBe(3);
    await pages.acceptRules(tag(A, 'r1'), 3);
    expect(await pages.listAcceptances(tag(A, 'r1'))).toEqual([{ userId: tag(A, 'u2'), revision: 2, acceptedAt: '2026-12-11T00:00:00Z' }]);
    expect(calls.slice(1, 3).map((x) => x.body)).toEqual([{ markdown: '1. Be kind', baseRevision: 2 }, { revision: 3 }]);
  });

  it('reads a welcome page never written', async () => {
    const { api } = fakeApi({ [A]: { 'GET /channels/w1/page': { id: 'w1', markdown: '', revision: 0, updatedAt: null } } });
    expect(await createPages(api).getPage(tag(A, 'w1'))).toEqual({ channelId: tag(A, 'w1'), markdown: '', revision: 0, updatedAt: null });
  });
});
