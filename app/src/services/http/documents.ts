import type { ChannelPage, DocumentComment, DocumentContent, DocumentNode, DocumentRevision, RulesAcceptance } from '@/types/models';
import type { DocumentService, PagesService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { readAllPages } from './acrossServers';
import { sameServer } from './messages';
import { tag, tagOrNull, untag } from './scopedId';

const isRec = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null;
const str = (v: unknown): v is string => typeof v === 'string';
const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const strOrNull = (v: unknown): v is string | null => v === null || str(v);
const unexpected = () => new ApiError('invalid_response', 'The server sent an unexpected answer.');
const items = (w: unknown): unknown[] => { if (!isRec(w) || !Array.isArray(w.items)) throw unexpected(); return w.items; };
const nextOf = (w: unknown) => (isRec(w) && str(w.nextCursor) ? w.nextCursor : null);
const pageQuery = (cursor: string | null) => { const q = new URLSearchParams({ limit: '100' }); if (cursor) q.set('cursor', cursor); return q; };

function toNode(origin: string, w: unknown): DocumentNode {
  if (!isRec(w) || !str(w.id) || !str(w.spaceId) || !strOrNull(w.parentId) || !str(w.title) || (w.status !== 'draft' && w.status !== 'published')
    || !num(w.revision) || !str(w.updatedAt) || !strOrNull(w.publishedAt ?? null)) throw unexpected();
  return { id: tag(origin, w.id), spaceId: tag(origin, w.spaceId), parentId: tagOrNull(origin, w.parentId), title: w.title, status: w.status, revision: w.revision, updatedAt: w.updatedAt, publishedAt: (w.publishedAt as string | null | undefined) ?? null };
}
function toContent(origin: string, w: unknown): DocumentContent {
  if (!isRec(w) || !str(w.id) || !str(w.markdown) || !num(w.revision)) throw unexpected();
  return { id: tag(origin, w.id), markdown: w.markdown, revision: w.revision };
}
function toRevision(origin: string, w: unknown): DocumentRevision {
  if (!isRec(w) || !num(w.revision) || !strOrNull(w.authorId) || !str(w.createdAt) || !str(w.note)) throw unexpected();
  return { revision: w.revision, authorId: tagOrNull(origin, w.authorId), createdAt: w.createdAt, note: w.note };
}
function toComment(origin: string, w: unknown): DocumentComment {
  if (!isRec(w) || !str(w.id) || !strOrNull(w.authorId) || !str(w.anchor) || !str(w.body) || !str(w.createdAt)) throw unexpected();
  return { id: tag(origin, w.id), authorId: tagOrNull(origin, w.authorId), anchor: w.anchor, body: w.body, createdAt: w.createdAt };
}
function toPage(origin: string, w: unknown): ChannelPage {
  if (!isRec(w) || !str(w.id) || !str(w.markdown) || !num(w.revision) || !strOrNull(w.updatedAt)) throw unexpected();
  const page: ChannelPage = { channelId: tag(origin, w.id), markdown: w.markdown, revision: w.revision, updatedAt: w.updatedAt };
  if ('acceptedRevision' in w) { if (w.acceptedRevision !== null && !num(w.acceptedRevision)) throw unexpected(); page.acceptedRevision = w.acceptedRevision; }
  return page;
}
function toAcceptance(origin: string, w: unknown): RulesAcceptance {
  if (!isRec(w) || !str(w.userId) || !num(w.revision) || !str(w.acceptedAt)) throw unexpected();
  return { userId: tag(origin, w.userId), revision: w.revision, acceptedAt: w.acceptedAt };
}

/** Documents and blog posts over HTTP (API.md "Documents", "Blogs"); every call goes to the id's server. */
export function createDocuments(api: ServerApi): DocumentService {
  const paged = <T,>(origin: string, path: `/${string}`, map: (origin: string, w: unknown) => T) => readAllPages(async (cursor) => {
    const w = await api.call(origin, path, { query: pageQuery(cursor) });
    return { items: items(w).map((x) => map(origin, x)), nextCursor: nextOf(w) };
  });
  return {
    async listTree(channelId) {
      const { origin, id } = untag(channelId);
      // A plain list (at most 1000 per channel), not a page.
      const w = await api.call(origin, `/channels/${id}/documents`);
      if (!Array.isArray(w)) throw unexpected();
      return w.map((n) => toNode(origin, n));
    },
    async listPosts(channelId) { const { origin, id } = untag(channelId); return paged(origin, `/channels/${id}/posts`, toNode); },
    async createDocument(channelId, input) {
      const { origin, id } = untag(channelId);
      const body: Record<string, unknown> = { title: input.title };
      if (input.parentId) body.parentId = sameServer(origin, input.parentId);
      if (input.markdown !== undefined) body.markdown = input.markdown;
      return toNode(origin, await api.call(origin, `/channels/${id}/documents`, { method: 'POST', body }));
    },
    async updateDocument(docId, patch) {
      const { origin, id } = untag(docId);
      const body: Record<string, unknown> = { ...patch };
      if (patch.parentId) body.parentId = sameServer(origin, patch.parentId);
      return toNode(origin, await api.call(origin, `/documents/${id}`, { method: 'PATCH', body }));
    },
    async publish(docId) { const { origin, id } = untag(docId); return toNode(origin, await api.call(origin, `/documents/${id}/publish`, { method: 'POST' })); },
    async deleteDocument(docId) { const { origin, id } = untag(docId); await api.call(origin, `/documents/${id}`, { method: 'DELETE' }); },
    async getContent(docId) { const { origin, id } = untag(docId); return toContent(origin, await api.call(origin, `/documents/${id}/content`)); },
    async save(docId, markdown, baseRevision, note) {
      const { origin, id } = untag(docId);
      const body: Record<string, unknown> = { markdown, baseRevision };
      if (note) body.note = note;
      return toContent(origin, await api.call(origin, `/documents/${id}/content`, { method: 'PUT', body }));
    },
    async listRevisions(docId) { const { origin, id } = untag(docId); return paged(origin, `/documents/${id}/revisions`, toRevision); },
    async getRevision(docId, revision) {
      const { origin, id } = untag(docId);
      const w = await api.call(origin, `/documents/${id}/revisions/${revision}`);
      if (!isRec(w) || !str(w.markdown)) throw unexpected();
      return { ...toRevision(origin, w), markdown: w.markdown };
    },
    async restoreRevision(docId, revision) {
      const { origin, id } = untag(docId);
      return toContent(origin, await api.call(origin, `/documents/${id}/revisions/${revision}/restore`, { method: 'POST' }));
    },
    async listComments(docId) { const { origin, id } = untag(docId); return paged(origin, `/documents/${id}/comments`, toComment); },
    async addComment(docId, anchor, body) {
      const { origin, id } = untag(docId);
      return toComment(origin, await api.call(origin, `/documents/${id}/comments`, { method: 'POST', body: { anchor, body } }));
    },
    async editComment(commentId, body) {
      const { origin, id } = untag(commentId);
      return toComment(origin, await api.call(origin, `/document-comments/${id}`, { method: 'PUT', body: { body } }));
    },
    async deleteComment(commentId) { const { origin, id } = untag(commentId); await api.call(origin, `/document-comments/${id}`, { method: 'DELETE' }); },
  };
}

/** Welcome and rules pages over HTTP (API.md "Channel pages"). */
export function createPages(api: ServerApi): PagesService {
  return {
    async getPage(channelId) { const { origin, id } = untag(channelId); return toPage(origin, await api.call(origin, `/channels/${id}/page`)); },
    async savePage(channelId, markdown, baseRevision) {
      const { origin, id } = untag(channelId);
      return toPage(origin, await api.call(origin, `/channels/${id}/page`, { method: 'PUT', body: { markdown, baseRevision } }));
    },
    async acceptRules(channelId, revision) { const { origin, id } = untag(channelId); await api.call(origin, `/channels/${id}/page/accept`, { method: 'POST', body: { revision } }); },
    async listAcceptances(channelId) {
      const { origin, id } = untag(channelId);
      return readAllPages(async (cursor) => {
        const w = await api.call(origin, `/channels/${id}/page/acceptances`, { query: pageQuery(cursor) });
        return { items: items(w).map((x) => toAcceptance(origin, x)), nextCursor: nextOf(w) };
      });
    },
  };
}
