import type { ForumPost, ForumSummary, ForumThread } from '@/types/models';
import type { CollaborationService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { readAllPages } from './acrossServers';
import { notAvailable } from './notAvailable';
import { sameServer, toMessage } from './messages';
import { tag, tagOrNull, untag } from './scopedId';

const isRec = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null;
const str = (v: unknown): v is string => typeof v === 'string';
const unexpected = () => new ApiError('invalid_response', 'The server sent an unexpected answer.');

/** A forum thread as the server sends it (REST or realtime), ids tagged with that server. */
export function toThread(origin: string, w: unknown): ForumThread {
  if (!isRec(w) || !str(w.id) || !str(w.channelId) || !str(w.title) || !Array.isArray(w.tags) || !w.tags.every(str)
    || !(w.authorId === null || str(w.authorId)) || typeof w.replyCount !== 'number' || !str(w.lastActivityAt)
    || typeof w.pinned !== 'boolean' || typeof w.locked !== 'boolean') throw unexpected();
  return {
    id: tag(origin, w.id), channelId: tag(origin, w.channelId), title: w.title, tags: w.tags as string[],
    authorId: tagOrNull(origin, w.authorId as string | null), replyCount: w.replyCount, lastActivityAt: w.lastActivityAt,
    pinned: w.pinned, locked: w.locked,
  };
}

/** A thread's post is a message of its channel with `threadId` set (API.md "Forums"). */
function toPost(origin: string, threadId: string, w: unknown): ForumPost {
  const m = toMessage(origin, w);
  return {
    id: m.id, threadId: m.threadId ?? threadId, authorId: m.authorId, body: m.body, markup: m.markup,
    createdAt: m.createdAt, editedAt: m.editedAt, replyToId: m.replyToId, attachments: m.attachments,
  };
}

const PAGE = '100';
const pageOf = <T,>(w: unknown, map: (item: unknown) => T) => {
  if (!isRec(w) || !Array.isArray(w.items)) throw unexpected();
  return { items: w.items.map(map), nextCursor: str(w.nextCursor) ? w.nextCursor : null };
};
const query = (cursor: string | null) => {
  const q = new URLSearchParams({ limit: PAGE });
  if (cursor) q.set('cursor', cursor);
  return q;
};

type Forums = Pick<CollaborationService, 'listThreads' | 'getForumSummaries' | 'getThread' | 'reply' | 'createThread' | 'updateThread' | 'deleteThread'>;

const toSummary = (origin: string, w: unknown): ForumSummary => {
  if (!isRec(w) || !str(w.channelId) || typeof w.archived !== 'boolean' || typeof w.threadCount !== 'number' || typeof w.postCount !== 'number'
    || !(w.lastActivityAt === null || str(w.lastActivityAt))) throw unexpected();
  const t = w.latestThread;
  if (t !== null && (!isRec(t) || !str(t.id) || !str(t.title) || !(t.authorId === null || str(t.authorId)) || !str(t.lastActivityAt))) throw unexpected();
  return {
    channelId: tag(origin, w.channelId), archived: w.archived, threadCount: w.threadCount, postCount: w.postCount, lastActivityAt: w.lastActivityAt,
    latestThread: t === null ? null : { id: tag(origin, t.id as string), title: t.title as string, authorId: tagOrNull(origin, t.authorId as string | null), lastActivityAt: t.lastActivityAt as string },
  };
};

/** Forum threads over HTTP. Every id names its server; calls go there only. */
export function createForums(api: ServerApi): Forums {
  return {
    async getForumSummaries(communityId) {
      const { origin, id } = untag(communityId);
      const w = await api.call(origin, `/communities/${id}/forums`);
      if (!Array.isArray(w)) throw unexpected();
      return w.map((x) => toSummary(origin, x));
    },
    async listThreads(channelId) {
      const { origin, id } = untag(channelId);
      return readAllPages(async (cursor) => pageOf(await api.call(origin, `/channels/${id}/threads`, { query: query(cursor) }), (t) => toThread(origin, t)));
    },
    async getThread(threadId) {
      const { origin, id } = untag(threadId);
      const [thread, posts] = await Promise.all([
        api.call(origin, `/threads/${id}`).then((t) => toThread(origin, t)),
        readAllPages(async (cursor) => pageOf(await api.call(origin, `/threads/${id}/posts`, { query: query(cursor) }), (p) => toPost(origin, threadId, p))),
      ]);
      return { thread, posts };
    },
    async reply(threadId, body, opts = {}) {
      const { origin, id } = untag(threadId);
      const replyToId = opts.replyToId ? sameServer(origin, opts.replyToId) : undefined;
      const sent = await api.call(origin, `/threads/${id}/posts`, {
        method: 'POST', idempotencyKey: crypto.randomUUID(),
        body: { body, markup: opts.markup ?? 'markdown', ...(replyToId ? { replyToId } : {}) },
      });
      return toPost(origin, threadId, sent);
    },
    async createThread(channelId, input) {
      const { origin, id } = untag(channelId);
      return toThread(origin, await api.call(origin, `/channels/${id}/threads`, {
        method: 'POST', idempotencyKey: crypto.randomUUID(),
        body: { title: input.title, tags: input.tags, body: input.body, markup: 'markdown' },
      }));
    },
    async updateThread(threadId, patch) {
      const { origin, id } = untag(threadId);
      return toThread(origin, await api.call(origin, `/threads/${id}`, { method: 'PATCH', body: patch }));
    },
    async deleteThread(threadId) {
      const { origin, id } = untag(threadId);
      await api.call(origin, `/threads/${id}`, { method: 'DELETE' });
    },
  };
}

/** Collaboration over HTTP: forums with the rest (polls, tasks, forms); anything missing stays `not_available`. */
export const liveCollaboration = (mock: CollaborationService, forums: Forums, rest: Omit<CollaborationService, keyof Forums>): CollaborationService => ({ ...notAvailable(mock), ...forums, ...rest });
