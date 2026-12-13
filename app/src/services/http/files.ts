import type { Attachment, Emote, MediaItem, StorageUse } from '@/types/models';
import type { FilesService, IconTarget } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { notAvailable } from './notAvailable';
import { readAllPages } from './acrossServers';
import { sameServer, tag, tagOrNull, untag } from './scopedId';
import { isRec, num, str } from './guards';

const unexpected = () => new ApiError('invalid_response', 'The server sent an unexpected answer.');
const KINDS = new Set(['image', 'video', 'file']);

/**
 * An attachment as the server sends it, with its id tagged; `url` stays the server's path (downloads go by id).
 * A kind this client doesn't know yet is offered as a plain file rather than failing the whole message page.
 */
export function toAttachment(origin: string, w: unknown): Attachment {
  if (!isRec(w) || !str(w.id) || !str(w.name) || !num(w.sizeBytes) || !str(w.kind) || !str(w.url)) throw unexpected();
  const kind = (KINDS.has(w.kind) ? w.kind : 'file') as Attachment['kind'];
  return { id: tag(origin, w.id), name: w.name, sizeBytes: w.sizeBytes, kind, url: w.url };
}

function toMedia(origin: string, w: unknown): MediaItem {
  if (!isRec(w) || !str(w.messageId) || !(w.authorId === null || str(w.authorId)) || !str(w.createdAt)) throw unexpected();
  return { ...toAttachment(origin, w), messageId: tag(origin, w.messageId), authorId: tagOrNull(origin, w.authorId as string | null), createdAt: w.createdAt };
}

function toEmote(origin: string, w: unknown): Emote {
  if (!isRec(w) || !str(w.id) || !str(w.communityId) || !str(w.name) || typeof w.animated !== 'boolean') throw unexpected();
  return { id: tag(origin, w.id), communityId: tag(origin, w.communityId), name: w.name, animated: w.animated };
}

function toStorage(w: unknown): StorageUse {
  if (!isRec(w) || !num(w.usedBytes) || !num(w.quotaBytes) || !num(w.maxUploadBytes)) throw unexpected();
  return { usedBytes: w.usedBytes, quotaBytes: w.quotaBytes, maxUploadBytes: w.maxUploadBytes };
}

const DESKTOP = 'Files and emotes work in the web client for now; the desktop app gets them in a later update.';

/** Where an icon lives on its server; a group must be on the community's server. */
function iconPath({ communityId, groupId }: IconTarget): { origin: string; path: `/${string}` } {
  const origin = groupId ? sameServer(communityId, groupId) : untag(communityId).origin;
  const community = untag(communityId).id;
  return { origin, path: groupId ? `/communities/${community}/groups/${untag(groupId).id}/icon` : `/communities/${community}/icon` };
}

/**
 * Files, media galleries and emotes over HTTP. Every id names its server; calls go there only.
 * `binary: false` (the desktop's text-only HTTP bridge) refuses every call rather than corrupt files.
 */
export function createFiles(api: ServerApi, { binary = true }: { binary?: boolean } = {}): FilesService {
  const live: FilesService = {
    async upload(channelId, file) {
      const { origin, id } = untag(channelId);
      return toAttachment(origin, await api.call(origin, `/channels/${id}/files`, { method: 'POST', raw: file, query: new URLSearchParams({ name: file.name }) }));
    },
    async download(fileId) {
      const { origin, id } = untag(fileId);
      return api.call<Blob>(origin, `/files/${id}`, { as: 'blob' });
    },
    async storage(communityId) {
      const { origin, id } = untag(communityId);
      return toStorage(await api.call(origin, `/communities/${id}/storage`));
    },
    async listMedia(channelId, kind) {
      const { origin, id } = untag(channelId);
      return readAllPages(async (cursor) => {
        const query = new URLSearchParams({ limit: '100' });
        if (kind) query.set('kind', kind);
        if (cursor) query.set('cursor', cursor);
        const w = await api.call<unknown>(origin, `/channels/${id}/media`, { query });
        if (!isRec(w) || !Array.isArray(w.items)) throw unexpected();
        return { items: w.items.map((m) => toMedia(origin, m)), nextCursor: str(w.nextCursor) ? w.nextCursor : null };
      });
    },
    async listEmotes(communityId) {
      const { origin, id } = untag(communityId);
      const w = await api.call<unknown>(origin, `/communities/${id}/emotes`);
      const list = Array.isArray(w) ? w : isRec(w) && Array.isArray(w.items) ? w.items : null;
      if (!list) throw unexpected();
      return list.map((e) => toEmote(origin, e));
    },
    async emoteImage(emoteId) {
      const { origin, id } = untag(emoteId);
      return api.call<Blob>(origin, `/emotes/${id}`, { as: 'blob' });
    },
    async addEmote(communityId, name, image) {
      const { origin, id } = untag(communityId);
      return toEmote(origin, await api.call(origin, `/communities/${id}/emotes`, { method: 'POST', raw: image, query: new URLSearchParams({ name }) }));
    },
    async renameEmote(emoteId, name) {
      const { origin, id } = untag(emoteId);
      return toEmote(origin, await api.call(origin, `/emotes/${id}`, { method: 'PATCH', body: { name } }));
    },
    async deleteEmote(emoteId) {
      const { origin, id } = untag(emoteId);
      await api.call(origin, `/emotes/${id}`, { method: 'DELETE' });
    },
    async iconImage(iconId) {
      const { origin, id } = untag(iconId);
      return api.call<Blob>(origin, `/icons/${id}`, { as: 'blob' });
    },
    async setIcon(target, image) {
      const { origin, path } = iconPath(target);
      const w = await api.call<unknown>(origin, path, { method: 'PUT', raw: image });
      if (!isRec(w) || !str(w.iconId)) throw unexpected();
      return tag(origin, w.iconId);
    },
    async removeIcon(target) {
      const { origin, path } = iconPath(target);
      await api.call(origin, path, { method: 'DELETE' });
    },
  };
  if (binary) return live;
  return notAvailable(live, DESKTOP);
}
