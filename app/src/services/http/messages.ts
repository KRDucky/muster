import type { Id, Message, Reaction } from '@/types/models';
import type { MessagingService, Page } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { tag, tagOrNull, untag } from './scopedId';
import { toAttachment } from './files';

/** Messages per request: a list page, or the first page of search results. */
const PAGE = '50';

const isRec = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null;
const str = (v: unknown): v is string => typeof v === 'string';
const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const strOrNull = (v: unknown): v is string | null => v === null || str(v);
/** `webhook` / `automation` (API.md "Messages"): `null`, or who posted it. */
const poster = (v: unknown): v is { name: string } | null => v === null || v === undefined || (isRec(v) && str(v.name));
const isReaction = (v: unknown): v is Reaction => isRec(v) && str(v.emoji) && num(v.count) && typeof v.byMe === 'boolean';

const unexpected = () => new ApiError('invalid_response', 'The server sent an unexpected answer.');

/** A server's message (REST or realtime), checked, with every id tagged with that server. */
export function toMessage(origin: string, wire: unknown): Message {
  if (!isRec(wire)) throw unexpected();
  const w = wire;
  if (!str(w.id) || !str(w.channelId) || !strOrNull(w.authorId) || !poster(w.webhook) || !poster(w.automation)
    || !str(w.body) || (w.markup !== 'markdown' && w.markup !== 'bbcode') || !str(w.createdAt) || !strOrNull(w.editedAt)
    || !strOrNull(w.replyToId ?? null) || !num(w.threadReplyCount) || typeof w.pinned !== 'boolean'
    || !Array.isArray(w.reactions) || !w.reactions.every(isReaction)
    || !strOrNull(w.threadId ?? null) || !(w.attachments === undefined || Array.isArray(w.attachments))) throw unexpected();
  const by = (w.webhook as { name: string } | null | undefined) ?? (w.automation as { name: string } | null | undefined);
  return {
    id: tag(origin, w.id), channelId: tag(origin, w.channelId),
    authorId: w.authorId === null ? null : tag(origin, w.authorId),
    ...(w.authorId === null && by ? { authorName: by.name } : {}),
    body: w.body, markup: w.markup, createdAt: w.createdAt, editedAt: w.editedAt,
    replyToId: tagOrNull(origin, (w.replyToId as string | null | undefined) ?? null),
    threadReplyCount: w.threadReplyCount, pinned: w.pinned,
    reactions: w.reactions.map((r) => ({ emoji: r.emoji, count: r.count, byMe: r.byMe })),
    threadId: tagOrNull(origin, (w.threadId as string | null | undefined) ?? null),
    attachments: ((w.attachments as unknown[] | undefined) ?? []).map((a) => toAttachment(origin, a)),
    // Link embeds are always empty on the server for now.
    embeds: [],
  };
}

function toPage(origin: string, wire: unknown): Page<Message> {
  if (!isRec(wire) || !Array.isArray(wire.items) || !strOrNull(wire.nextCursor ?? null)) throw unexpected();
  return { items: wire.items.map((m) => toMessage(origin, m)), nextCursor: (wire.nextCursor as string | null | undefined) ?? null };
}

/** The wire id of `scoped`, which must be on `origin`'s server (a reply or a file sent along). */
export function sameServer(origin: string, scoped: Id): string {
  const other = untag(scoped);
  if (other.origin !== origin) throw new ApiError('invalid_id', 'This item does not belong to a known server.');
  return other.id;
}

/** Chat over HTTP (API.md "Messages"). Every id names its server; calls go to that server only. */
export function createMessaging(api: ServerApi): MessagingService {
  const onMessage = async (messageId: Id, path: string, settings: Parameters<ServerApi['call']>[2]) => {
    const { origin, id } = untag(messageId);
    return toMessage(origin, await api.call(origin, `/messages/${id}${path}`, settings));
  };
  return {
    async listMessages(channelId, cursor) {
      const { origin, id } = untag(channelId);
      const query = new URLSearchParams({ limit: PAGE });
      if (cursor) query.set('cursor', cursor);
      return toPage(origin, await api.call(origin, `/channels/${id}/messages`, { query }));
    },
    async send(channelId, body, opts = {}) {
      const { origin, id } = untag(channelId);
      const replyToId = opts.replyToId ? sameServer(origin, opts.replyToId) : undefined;
      const attachmentIds = opts.attachmentIds?.map((a) => sameServer(origin, a));
      const sent = await api.call(origin, `/channels/${id}/messages`, {
        method: 'POST', idempotencyKey: crypto.randomUUID(),
        body: { body, markup: opts.markup ?? 'markdown', ...(replyToId ? { replyToId } : {}), ...(attachmentIds?.length ? { attachmentIds } : {}) },
      });
      return toMessage(origin, sent);
    },
    edit: (messageId, body) => onMessage(messageId, '', { method: 'PATCH', body: { body } }),
    async remove(messageId) {
      const { origin, id } = untag(messageId);
      await api.call(origin, `/messages/${id}`, { method: 'DELETE' });
    },
    setReaction: (messageId, emoji, on) => onMessage(messageId, `/reactions/${encodeURIComponent(emoji)}`, { method: on ? 'PUT' : 'DELETE' }),
    setPinned: (messageId, pinned) => onMessage(messageId, '/pin', { method: 'PUT', body: { pinned } }),
    async search(channelId, q) {
      const { origin, id } = untag(channelId);
      const query = new URLSearchParams({ q: q.trim(), limit: PAGE });
      return toPage(origin, await api.call(origin, `/channels/${id}/messages/search`, { query })).items;
    },
    async typing(channelId) {
      const { origin, id } = untag(channelId);
      await api.call(origin, `/channels/${id}/typing`, { method: 'POST' });
    },
  };
}
