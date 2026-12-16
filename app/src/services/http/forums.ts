import type { ForumAuthorStats, ForumPost, ForumSummary, ForumThread, ForumTopic, Paged } from '@/types/models';
import type { CollaborationService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { readAllPages } from './acrossServers';
import { notAvailable } from './notAvailable';
import { sameServer, toMessage } from './messages';
import { tag, tagOrNull, untag } from './scopedId';
import { isRec, str } from './guards';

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

/** A thread's post is a message of its channel with `threadId` and `postNumber` set (API.md "Forums"). */
function toPost(origin: string, threadId: string, w: unknown): ForumPost {
  const m = toMessage(origin, w);
  const number = isRec(w) && typeof w.postNumber === 'number' ? w.postNumber : 0;
  return {
    id: m.id, threadId: m.threadId ?? threadId, number, authorId: m.authorId, body: m.body, markup: m.markup,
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

type Forums = Pick<CollaborationService, 'listThreads' | 'getForumSummaries' | 'getThread' | 'reply' | 'createThread' | 'updateThread' | 'deleteThread'
  | 'listTopics' | 'getTopicPage' | 'markTopicRead' | 'markForumAreaRead' | 'locatePost'>;

const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

/** A numbered page (`?page=`): `{ items, page, pageCount, total }`. */
const numberedOf = <T,>(w: unknown, map: (item: unknown) => T): Paged<T> & { raw: Record<string, unknown> } => {
  if (!isRec(w) || !Array.isArray(w.items) || !num(w.page) || !num(w.pageCount) || !num(w.total)) throw unexpected();
  return { items: w.items.map(map), page: w.page, pageCount: w.pageCount, total: w.total, raw: w };
};

/** A topic card: a thread plus its preview, last post, repliers and unread state. */
const toTopic = (origin: string, w: unknown): ForumTopic => {
  const thread = toThread(origin, w);
  if (!isRec(w) || typeof w.preview !== 'string' || !num(w.lastPostNumber) || !(w.lastPosterId === null || str(w.lastPosterId))
    || !Array.isArray(w.recentRepliers) || !w.recentRepliers.every(str) || !num(w.replierCount) || typeof w.unread !== 'boolean'
    || !(w.firstUnreadNumber === null || num(w.firstUnreadNumber))) throw unexpected();
  return {
    ...thread, preview: w.preview, lastPostNumber: w.lastPostNumber, lastPosterId: tagOrNull(origin, w.lastPosterId as string | null),
    recentRepliers: (w.recentRepliers as string[]).map((id) => tag(origin, id)), replierCount: w.replierCount, unread: w.unread,
    firstUnreadNumber: w.firstUnreadNumber as number | null,
  };
};

const toAuthors = (origin: string, w: unknown): Record<string, ForumAuthorStats> => {
  if (!isRec(w)) throw unexpected();
  return Object.fromEntries(Object.entries(w).map(([id, a]) => {
    if (!isRec(a) || !num(a.postCount) || !(a.joinedAt === null || str(a.joinedAt))) throw unexpected();
    return [tag(origin, id), { postCount: a.postCount, joinedAt: a.joinedAt as string | null }];
  }));
};

const toSummary = (origin: string, w: unknown): ForumSummary => {
  if (!isRec(w) || !str(w.channelId) || typeof w.archived !== 'boolean' || typeof w.threadCount !== 'number' || typeof w.postCount !== 'number'
    || !(w.lastActivityAt === null || str(w.lastActivityAt))) throw unexpected();
  const t = w.latestThread;
  if (t !== null && (!isRec(t) || !str(t.id) || !str(t.title) || !(t.authorId === null || str(t.authorId)) || !str(t.lastActivityAt))) throw unexpected();
  if (typeof w.unread !== 'boolean') throw unexpected();
  return {
    channelId: tag(origin, w.channelId), archived: w.archived, threadCount: w.threadCount, postCount: w.postCount, lastActivityAt: w.lastActivityAt,
    unread: w.unread,
    latestThread: t === null ? null : { id: tag(origin, t.id as string), title: t.title as string, authorId: tagOrNull(origin, t.authorId as string | null), lastActivityAt: t.lastActivityAt as string },
  };
};

/** Forum threads over HTTP. Every id names its server; calls go there only. */
export function createForums(api: ServerApi): Forums {
  return {
    async getForumSummaries(communityId) {
      const { origin, id } = untag(communityId);
      const w = await api.call(origin, `/communities/${id}/forums`);
      if (!isRec(w) || !Array.isArray(w.forums) || !(w.newestMemberId === null || str(w.newestMemberId))) throw unexpected();
      return { forums: w.forums.map((x) => toSummary(origin, x)), newestMemberId: tagOrNull(origin, w.newestMemberId as string | null) };
    },
    async listTopics(channelId, page, tag) {
      const { origin, id } = untag(channelId);
      const query = new URLSearchParams({ page: String(page) });
      if (tag) query.set('tag', tag);
      const { raw, ...listed } = numberedOf(await api.call(origin, `/channels/${id}/threads`, { query }), (t) => toTopic(origin, t));
      if (!Array.isArray(raw.tags) || !raw.tags.every(str)) throw unexpected();
      return { ...listed, tags: raw.tags as string[] };
    },
    async getTopicPage(threadId, page) {
      const { origin, id } = untag(threadId);
      const [thread, w] = await Promise.all([
        api.call(origin, `/threads/${id}`).then((t) => toThread(origin, t)),
        api.call(origin, `/threads/${id}/posts`, { query: new URLSearchParams({ page: String(page) }) }),
      ]);
      const listed = numberedOf(w, (p) => toPost(origin, threadId, p));
      return { thread, posts: listed.items, authors: toAuthors(origin, listed.raw.authors), page: listed.page, pageCount: listed.pageCount, total: listed.total };
    },
    async markTopicRead(threadId, number) {
      const { origin, id } = untag(threadId);
      await api.call(origin, `/threads/${id}/read`, { method: 'POST', body: { number } });
    },
    async markForumAreaRead(communityId, groupId) {
      const { origin, id } = untag(communityId);
      // The base group (`<community>#community`, see features/communities/groups.ts) is the community-wide forums.
      const group = groupId === null || groupId.endsWith('#community') ? null : sameServer(origin, groupId);
      await api.call(origin, `/communities/${id}/forums/read`, { method: 'POST', body: { groupId: group } });
    },
    async locatePost(postId) {
      const { origin, id } = untag(postId);
      const w = await api.call(origin, `/forum-posts/${id}`);
      if (!isRec(w) || !str(w.threadId) || !str(w.channelId) || !num(w.postNumber) || !num(w.page)) throw unexpected();
      return { threadId: tag(origin, w.threadId), channelId: tag(origin, w.channelId), postNumber: w.postNumber, page: w.page };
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
