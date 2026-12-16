import type { Category, Channel, ChannelType, Community, CommunityKind, GameGroup, Id, RecruitmentStatus, User } from '@/types/models';
import { CHANNEL_TYPES } from '@/types/models';
import type { ChannelPatch, CommunityService, NewChannelInput, Page, ServerConnectionService } from '../types';
import type { VoiceProfileId } from '../media';
import type { ServerApi } from './serverAccess';
import type { UserDirectory, WireUser } from './identity';
import { ApiError } from './client';
import { acrossServers, readAllPages } from './acrossServers';
import { notAvailable } from './notAvailable';
import { sameServer, tag, tagOrNull, untag } from './scopedId';
import { inviteLink, parseInvite } from '@/lib/inviteLink';
import { isVoiceProfileId } from '@/lib/voiceQuality';
import { isRec, num, str, strOrNull } from './guards';

/** API.md "Communities": what the server sends, checked before use. */
interface WireCommunity { id: string; name: string; tag: string; description: string; ownerId: string; recruitment: string; memberCount: number; iconId?: string | null; voiceQuality?: string }
interface WireGroup { id: string; name: string; game: string | null; position: number; iconId?: string | null }
interface WireCategory { id: string; groupId: string | null; name: string; position: number }
interface WireChannel {
  id: string; groupId: string | null; categoryId: string | null; type: string; name: string; topic: string;
  position: number; archived: boolean; unreadCount: number; mentionCount: number; voiceQuality?: string | null;
}
interface WireMember { userId: string; username: string; displayName: string }


const isCommunity = (v: unknown): v is WireCommunity => isRec(v) && str(v.id) && str(v.name) && str(v.tag) && str(v.description) && str(v.ownerId) && num(v.memberCount);
const isGroup = (v: unknown): v is WireGroup => isRec(v) && str(v.id) && str(v.name) && strOrNull(v.game) && num(v.position);
const isCategory = (v: unknown): v is WireCategory => isRec(v) && str(v.id) && strOrNull(v.groupId) && str(v.name) && num(v.position);
const isChannel = (v: unknown): v is WireChannel => isRec(v) && str(v.id) && strOrNull(v.groupId) && strOrNull(v.categoryId) && str(v.type)
  && str(v.name) && str(v.topic) && num(v.position) && typeof v.archived === 'boolean' && num(v.unreadCount) && num(v.mentionCount);
interface WireDirect { id: string; type: string; name: string; unreadCount: number; mentionCount: number; participantIds: string[] }
const isDirect = (v: unknown): v is WireDirect => isRec(v) && str(v.id) && v.type === 'dm' && str(v.name) && num(v.unreadCount) && num(v.mentionCount)
  && Array.isArray(v.participantIds) && v.participantIds.every(str);
const isMember = (v: unknown): v is WireMember => isRec(v) && str(v.userId) && str(v.username) && str(v.displayName);

const RECRUITMENT = new Set<string>(['open', 'application', 'closed']);
const TYPES = new Set<string>(CHANNEL_TYPES);
const byPosition = <T extends { position: number }>(a: T, b: T) => a.position - b.position;

export function toCommunity(origin: string, w: WireCommunity, myId: string | undefined): Community {
  return {
    id: tag(origin, w.id), instanceId: origin, name: w.name, tag: w.tag, description: w.description,
    memberCount: w.memberCount, onlineCount: null, myRole: w.ownerId === myId ? 'Owner' : 'Member',
    recruitment: (RECRUITMENT.has(w.recruitment) ? w.recruitment : 'closed') as RecruitmentStatus,
    iconId: tagOrNull(origin, typeof w.iconId === 'string' ? w.iconId : null),
    games: [], language: '', region: '', featured: false, affiliatedCommunityIds: [],
    // Servers before the setting carried today's level.
    voiceQuality: isVoiceProfileId(w.voiceQuality) ? w.voiceQuality : 'broadcast',
  };
}

/** Types this client doesn't know are left out. */
function toChannel(origin: string, communityId: Id, w: WireChannel): Channel | null {
  const type = w.type;
  if (!TYPES.has(type)) return null;
  return {
    id: tag(origin, w.id), type: type as ChannelType, name: w.name, topic: w.topic, communityId,
    groupId: tagOrNull(origin, w.groupId), categoryId: tagOrNull(origin, w.categoryId), archived: w.archived,
    unreadCount: w.unreadCount, mentionCount: w.mentionCount,
    voiceQuality: isVoiceProfileId(w.voiceQuality) ? w.voiceQuality : null,
  };
}

/** Categories in one group, then that group's channels with no category under "Channels". */
function categoriesOf(origin: string, groupId: Id, wireGroup: string | null, categories: WireCategory[], channels: WireChannel[]): Category[] {
  const mine = channels.filter((c) => c.groupId === wireGroup).sort(byPosition);
  const own = categories.filter((c) => c.groupId === wireGroup).sort(byPosition);
  const result: Category[] = own.map((c) => ({
    id: tag(origin, c.id), name: c.name, channelIds: mine.filter((ch) => ch.categoryId === c.id).map((ch) => tag(origin, ch.id)),
  }));
  // Only this group's categories: a channel filed under another group's category shows loose here instead of vanishing.
  const known = new Set(own.map((c) => c.id));
  const loose = mine.filter((ch) => ch.categoryId === null || !known.has(ch.categoryId));
  if (loose.length) result.push({ id: `${groupId}#uncategorized`, name: 'Channels', channelIds: loose.map((ch) => tag(origin, ch.id)) });
  return result;
}

/** The navigator's pseudo ids stand for "none" on the wire: `<community>#community`, `<group>#uncategorized`. */
const isPseudo = (id: Id) => id.endsWith('#community') || id.endsWith('#uncategorized');
/** A group or category id as the server knows it, checked to be on the community's server. */
function wireRef(communityId: Id, id: Id | null): string | null {
  if (id === null || isPseudo(id)) return null;
  sameServer(communityId, id);
  return untag(id).id;
}
/** Last among siblings, within the server's 0–10000 (imports can already sit at 10000). */
const nextPosition = (items: { position: number }[]) => Math.min(10000, items.reduce((max, x) => Math.max(max, x.position + 1), 0));
const unexpected = () => new ApiError('invalid_response', 'The server sent an unexpected answer.');

export function createCommunities(
  api: ServerApi,
  directory: UserDirectory,
  servers: ServerConnectionService,
  onLeftOut: (list: string, origins: string[]) => void,
) {
  const channelCache = new Map<Id, Channel>();
  const myIds = new Map<string, Promise<string | undefined>>();
  /**
   * Each server's session count, moved on when its account goes (signed out, session ended, awaiting approval):
   * a read started in an earlier session keeps and returns nothing (`fresh`). A reconnect is the same session.
   */
  const sessions = new Map<string, number>();
  const begin = (origin: string) => {
    const session = sessions.get(origin) ?? 0;
    return { since: directory.version(), current: () => (sessions.get(origin) ?? 0) === session };
  };
  const fresh = <T>(read: ReturnType<typeof begin>, value: T): T => {
    if (!read.current()) throw new ApiError('unauthorized', 'Sign in to a server to continue.');
    return value;
  };
  // A session change on a server may be another account: forget who I am there and what I could see. When the
  // account goes, so do the reads still running for it (nobody joins them now).
  servers.subscribe((origin, state) => {
    myIds.delete(origin);
    for (const id of channelCache.keys()) if (id.startsWith(`${origin}|`)) channelCache.delete(id);
    if (state !== 'signed-out' && state !== 'pending-approval') return;
    sessions.set(origin, (sessions.get(origin) ?? 0) + 1);
    directReads.delete(origin);
    for (const id of channelReads.keys()) if (id.startsWith(`${origin}|`)) channelReads.delete(id);
  });

  const all = <T>(origin: string, path: `/${string}`, keep: (v: unknown) => v is T) =>
    readAllPages<unknown>((cursor) => {
      const query = new URLSearchParams({ limit: '100' });
      if (cursor) query.set('cursor', cursor);
      return api.call<Page<unknown>>(origin, path, { query });
    }).then((items) => items.filter(keep));

  const myId = (origin: string) => {
    let id = myIds.get(origin);
    if (!id) {
      const asked: Promise<string | undefined> = api.call<WireUser>(origin, '/auth/me').then((u) => u.id, () => { if (myIds.get(origin) === asked) myIds.delete(origin); return undefined; });
      id = asked;
      myIds.set(origin, id);
    }
    return id;
  };

  async function communitiesOn(origin: string): Promise<Community[]> {
    const read = begin(origin);
    const [list, me] = await Promise.all([all(origin, '/communities', isCommunity), myId(origin)]);
    return fresh(read, list).map((w) => toCommunity(origin, w, me)).sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }));
  }

  /** One read at a time per key: callers that ask while it runs share it; nothing is kept after. */
  const shared = <T>(reads: Map<string, Promise<T>>, key: string, read: () => Promise<T>): Promise<T> => {
    let running = reads.get(key);
    if (!running) {
      const started: Promise<T> = read().finally(() => { if (reads.get(key) === started) reads.delete(key); });
      running = started;
      reads.set(key, running);
    }
    return running;
  };
  const channelReads = new Map<Id, Promise<{ origin: string; wire: WireChannel[]; channels: Channel[] }>>();
  const directReads = new Map<string, Promise<Channel[]>>();

  /** A community's channels: its groups and its channel list load together and read them once. */
  const channelsOf = (communityId: Id) => shared(channelReads, communityId, async () => {
    const { origin, id } = untag(communityId);
    const read = begin(origin);
    const wire = await all(origin, `/communities/${id}/channels`, isChannel);
    const channels = wire.map((w) => toChannel(origin, communityId, w)).filter((c): c is Channel => c !== null);
    // A channel the list no longer has was deleted (or hidden from me): forget it.
    if (read.current()) {
      for (const [cid, c] of channelCache) if (c.communityId === communityId) channelCache.delete(cid);
      channels.forEach((c) => channelCache.set(c.id, c));
    }
    return fresh(read, { origin, wire: wire.filter((w) => channels.some((c) => c.id === tag(origin, w.id))), channels });
  });

  /**
   * A conversation: the other participant's name comes with it, so the directory learns it (and
   * renames). The list has no username, so a handle already known is kept. Without my own id there
   * is no telling who "the other" is, so nobody is named.
   */
  function toDirect(origin: string, w: WireDirect, me: string | undefined, read: ReturnType<typeof begin>): Channel {
    const other = me === undefined ? undefined : w.participantIds.find((p) => p !== me);
    if (other) directory.put(origin, { id: other, username: '', displayName: w.name }, undefined, read.since);
    const channel: Channel = {
      id: tag(origin, w.id), type: 'dm', name: w.name, topic: '', communityId: null, groupId: null, categoryId: null, archived: false,
      unreadCount: w.unreadCount, mentionCount: w.mentionCount, participantIds: w.participantIds.map((p) => tag(origin, p)),
    };
    if (read.current()) channelCache.set(channel.id, channel);
    return channel;
  }

  /** One server's conversations; parallel channel lookups share one read. */
  const directOn = (origin: string) => shared(directReads, origin, async () => {
    const read = begin(origin);
    const [list, me] = await Promise.all([all(origin, '/direct-channels', isDirect), myId(origin)]);
    return fresh(read, list.map((w) => toDirect(origin, w, me, read)));
  });

  const live = {
    listInstances: () => servers.list(),

    listMyCommunities: () => {
      // Servers already down are left out up front, alongside any that fail now.
      const down = api.unreachable();
      return acrossServers(api.signedIn(), communitiesOn, (failed) => onLeftOut('communities', [...down, ...failed]));
    },

    async getGroups(communityId: Id): Promise<GameGroup[]> {
      const { origin, id } = untag(communityId);
      const read = begin(origin);
      const [groups, categories, { wire }, members] = await Promise.all([
        all(origin, `/communities/${id}/groups`, isGroup),
        all(origin, `/communities/${id}/categories`, isCategory),
        channelsOf(communityId),
        all(origin, `/communities/${id}/members`, isMember),
      ]);
      fresh(read, members).forEach((m) => directory.put(origin, { id: m.userId, username: m.username, displayName: m.displayName }, undefined, read.since));
      const wide = `${communityId}#community`;
      return [
        { id: wide, communityId, name: 'Community', game: null, categories: categoriesOf(origin, wide, null, categories, wire) },
        ...groups.sort(byPosition).map((g) => {
          const gid = tag(origin, g.id);
          return { id: gid, communityId, name: g.name, game: g.game, iconId: tagOrNull(origin, typeof g.iconId === 'string' ? g.iconId : null), categories: categoriesOf(origin, gid, g.id, categories, wire) };
        }),
      ];
    },

    getChannels: async (communityId: Id) => (await channelsOf(communityId)).channels,

    listDirectChannels: () => {
      // Each server lists its conversations newest first, but sends no time to merge them by:
      // servers follow one another until the API carries a last-activity time.
      const down = api.unreachable();
      return acrossServers(api.signedIn(), directOn, (failed) => onLeftOut('dms', [...down, ...failed]));
    },

    async openDirect(serverId: Id, userId: Id): Promise<Channel> {
      if (untag(userId).origin !== serverId) throw new ApiError('invalid_id', 'This person is on another server.');
      const read = begin(serverId);
      const wire = await api.call<unknown>(serverId, '/direct-channels', { method: 'POST', body: { userId: untag(userId).id } });
      if (!isDirect(wire)) throw unexpected();
      return fresh(read, toDirect(serverId, wire, await myId(serverId), read));
    },

    async listMembers(communityId: Id): Promise<User[]> {
      const { origin, id } = untag(communityId);
      // Who is not offline (API.md "Presence"); events keep it current. Without it, what was known stays.
      const read = begin(origin);
      const [members, present] = await Promise.all([
        all(origin, `/communities/${id}/members`, isMember),
        // Anything but a list of entries is no presence (what was known stays).
        api.call<unknown>(origin, `/communities/${id}/presence`).then((r) => (isRec(r) && Array.isArray(r.items) ? r.items.filter(isRec) : undefined), () => undefined),
      ]);
      const presence = present && new Map(present.map((p) => [p.userId, p.presence as User['presence']]));
      return fresh(read, members).map((m) => directory.put(origin, { id: m.userId, username: m.username, displayName: m.displayName }, presence && (presence.get(m.userId) ?? 'offline'), read.since));
    },

    async getMyPermissions(communityId: Id): Promise<string[]> {
      const { origin, id } = untag(communityId);
      const w = await api.call<unknown>(origin, `/communities/${id}`);
      if (!isRec(w) || !Array.isArray(w.permissions) || !w.permissions.every(str)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return w.isOwner === true ? ['*'] : (w.permissions as string[]);
    },

    async getChannel(channelId: Id): Promise<Channel> {
      const cached = channelCache.get(channelId);
      if (cached) return cached;
      const { origin } = untag(channelId);
      // A conversation is one list call away; community channels may take several.
      // A server without conversations (or one that fails to list them) still has community channels.
      const direct = (await directOn(origin).catch(() => [] as Channel[])).find((c) => c.id === channelId);
      if (direct) return direct;
      for (const community of await communitiesOn(origin)) {
        // Stop at the first community that has it: most deep links hit early.
        // oxlint-disable-next-line no-await-in-loop
        const found = (await channelsOf(community.id)).channels.find((c) => c.id === channelId);
        if (found) return found;
      }
      throw new ApiError('not_found', 'This channel no longer exists or you cannot see it.');
    },

    async listKinds(serverId: Id): Promise<CommunityKind[]> {
      const reply = await api.call<unknown>(serverId, '/communities/kinds');
      const items = isRec(reply) && Array.isArray(reply.items) ? reply.items : [];
      return items.flatMap((k): CommunityKind[] => {
        if (!isRec(k) || !str(k.id) || !str(k.name) || !str(k.summary) || !Array.isArray(k.categories)) return [];
        const categories = k.categories.flatMap((c) => {
          if (!isRec(c) || !str(c.name) || !Array.isArray(c.channels)) return [];
          const channels = c.channels.flatMap((ch) => (isRec(ch) && str(ch.name) && str(ch.type) && TYPES.has(ch.type) ? [{ type: ch.type as ChannelType, name: ch.name }] : []));
          return [{ name: c.name, channels }];
        });
        return [{ id: k.id, name: k.name, summary: k.summary, categories }];
      });
    },

    async setVoiceQuality(communityId: Id, preset: VoiceProfileId): Promise<Community> {
      const { origin, id } = untag(communityId);
      const path = `/communities/${id}` as const;
      // PUT replaces name, tag and description: send back what the server has now.
      const current = await api.call<unknown>(origin, path);
      if (!isCommunity(current)) throw unexpected();
      const body = { name: current.name, tag: current.tag, description: current.description, voiceQuality: preset };
      const updated = await api.call<unknown>(origin, path, { method: 'PUT', body });
      if (!isCommunity(updated)) throw unexpected();
      return toCommunity(origin, updated, await myId(origin));
    },

    async createCommunity(serverId: Id, input: { name: string; tag: string; description: string; kind?: string }): Promise<Community> {
      const created = await api.call<unknown>(serverId, '/communities', { method: 'POST', body: input });
      if (!isCommunity(created)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return toCommunity(serverId, created, await myId(serverId));
    },

    async createInvite(communityId: Id, input: { maxUses: number; expiresInHours: number }) {
      const { origin, id } = untag(communityId);
      const invite = await api.call<unknown>(origin, `/communities/${id}/invites`, { method: 'POST', body: input });
      if (!isRec(invite) || !str(invite.code)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return { code: invite.code, link: inviteLink(origin, invite.code) };
    },

    async previewInvite(serverId: Id, code: string) {
      let preview: unknown;
      try {
        preview = await api.call<unknown>(serverId, `/invites/${encodeURIComponent(code)}`, { auth: false });
      } catch (error) {
        if (error instanceof ApiError && error.status === 404) throw new ApiError('invite_invalid', 'This invite is unknown, used up, expired or revoked.', 404);
        throw error;
      }
      if (!isRec(preview) || !str(preview.communityName) || typeof preview.usable !== 'boolean') throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return {
        communityName: preview.communityName,
        communityTag: str(preview.communityTag) ? preview.communityTag : '',
        serverName: str(preview.serverName) ? preview.serverName : '',
        registration: str(preview.registration) ? preview.registration : 'closed',
        usable: preview.usable,
      };
    },

    async joinByInvite(input: string, serverId?: Id): Promise<Community> {
      const invite = parseInvite(input);
      const origin = invite && 'origin' in invite ? invite.origin : serverId;
      if (!invite || !origin) throw new ApiError('invalid_invite', 'Paste an invite link, or choose a server for the code.');
      // An invite only ever goes to the server it names: never to another signed-in server.
      if (!api.signedIn().includes(origin)) {
        throw new ApiError('not_signed_in', `Sign in to ${new URL(origin).host} first, then open the invite again.`);
      }
      let joined: unknown;
      try {
        joined = await api.call<unknown>(origin, '/communities/join', { method: 'POST', body: { code: invite.code } });
      } catch (error) {
        if (error instanceof ApiError && error.status === 404) throw new ApiError('invite_invalid', 'This invite is unknown, used up, expired or revoked.', 404);
        throw error;
      }
      if (!isCommunity(joined)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return toCommunity(origin, joined, await myId(origin));
    },

    async leaveCommunity(communityId: Id) {
      const { origin, id } = untag(communityId);
      await api.call(origin, `/communities/${id}/leave`, { method: 'POST', body: {} });
    },
    async markRead(channelId: Id) {
      const { origin, id } = untag(channelId);
      await api.call(origin, `/channels/${id}/read`, { method: 'POST', body: {} });
    },
    async createChannel(communityId: Id, input: NewChannelInput): Promise<Channel> {
      const { origin, id } = untag(communityId);
      const read = begin(origin);
      const groupId = wireRef(communityId, input.groupId);
      const categoryId = wireRef(communityId, input.categoryId);
      const siblings = (await all(origin, `/communities/${id}/channels`, isChannel)).filter((c) => c.groupId === groupId && c.categoryId === categoryId);
      const created = await api.call<unknown>(origin, `/communities/${id}/channels`, {
        method: 'POST', body: { type: input.type, name: input.name, topic: input.topic ?? '', groupId, categoryId, position: nextPosition(siblings) },
      });
      const channel = isChannel(created) ? toChannel(origin, communityId, created) : null;
      if (!channel) throw unexpected();
      if (read.current()) channelCache.set(channel.id, channel);
      return fresh(read, channel);
    },

    async updateChannel(communityId: Id, channelId: Id, patch: ChannelPatch): Promise<Channel> {
      const origin = sameServer(communityId, channelId);
      const read = begin(origin);
      const path = `/communities/${untag(communityId).id}/channels/${untag(channelId).id}` as const;
      // PUT replaces every editable field: start from what the server has now.
      const current = await api.call<unknown>(origin, path);
      if (!isChannel(current)) throw unexpected();
      const body = {
        name: patch.name ?? current.name,
        topic: patch.topic ?? current.topic,
        categoryId: patch.categoryId === undefined ? current.categoryId : wireRef(communityId, patch.categoryId),
        position: patch.position ?? current.position,
        archived: patch.archived ?? current.archived,
        // Absent keeps the server's setting; only send it when it changes.
        ...(patch.voiceQuality === undefined ? {} : { voiceQuality: patch.voiceQuality }),
      };
      const updated = await api.call<unknown>(origin, path, { method: 'PUT', body });
      const channel = isChannel(updated) ? toChannel(origin, communityId, updated) : null;
      if (!channel) throw unexpected();
      if (read.current()) channelCache.set(channel.id, channel);
      return fresh(read, channel);
    },

    async deleteChannel(communityId: Id, channelId: Id) {
      const origin = sameServer(communityId, channelId);
      await api.call(origin, `/communities/${untag(communityId).id}/channels/${untag(channelId).id}`, { method: 'DELETE' });
      channelCache.delete(channelId);
    },

    async createCategory(communityId: Id, input: { name: string; groupId: Id | null }): Promise<Category> {
      const { origin, id } = untag(communityId);
      const groupId = wireRef(communityId, input.groupId);
      const siblings = (await all(origin, `/communities/${id}/categories`, isCategory)).filter((c) => c.groupId === groupId);
      const created = await api.call<unknown>(origin, `/communities/${id}/categories`, {
        method: 'POST', body: { name: input.name, groupId, position: nextPosition(siblings) },
      });
      if (!isCategory(created)) throw unexpected();
      return { id: tag(origin, created.id), name: created.name, channelIds: [] };
    },

    async renameCategory(communityId: Id, categoryId: Id, name: string) {
      const origin = sameServer(communityId, categoryId);
      const { id } = untag(communityId);
      const wire = untag(categoryId).id;
      const current = (await all(origin, `/communities/${id}/categories`, isCategory)).find((c) => c.id === wire);
      if (!current) throw new ApiError('not_found', 'This category no longer exists.');
      await api.call(origin, `/communities/${id}/categories/${wire}`, { method: 'PUT', body: { name, position: current.position } });
    },

    async moveCategory(communityId: Id, categoryId: Id, position: number) {
      const origin = sameServer(communityId, categoryId);
      const { id } = untag(communityId);
      const wire = untag(categoryId).id;
      const current = (await all(origin, `/communities/${id}/categories`, isCategory)).find((c) => c.id === wire);
      if (!current) throw new ApiError('not_found', 'This category no longer exists.');
      await api.call(origin, `/communities/${id}/categories/${wire}`, { method: 'PUT', body: { name: current.name, position } });
    },

    async deleteCategory(communityId: Id, categoryId: Id) {
      const origin = sameServer(communityId, categoryId);
      await api.call(origin, `/communities/${untag(communityId).id}/categories/${untag(categoryId).id}`, { method: 'DELETE' });
    },

    async createGroup(communityId: Id, input: { name: string; game: string | null }): Promise<GameGroup> {
      const { origin, id } = untag(communityId);
      const existing = await all(origin, `/communities/${id}/groups`, isGroup);
      const created = await api.call<unknown>(origin, `/communities/${id}/groups`, {
        method: 'POST', body: { name: input.name, game: input.game, position: nextPosition(existing) },
      });
      if (!isGroup(created)) throw unexpected();
      return { id: tag(origin, created.id), communityId, name: created.name, game: created.game, categories: [] };
    },

    async updateGroup(communityId: Id, groupId: Id, input: { name: string; game: string | null }) {
      const origin = sameServer(communityId, groupId);
      const { id } = untag(communityId);
      const wire = untag(groupId).id;
      const current = (await all(origin, `/communities/${id}/groups`, isGroup)).find((g) => g.id === wire);
      if (!current) throw new ApiError('not_found', 'This game group no longer exists.');
      await api.call(origin, `/communities/${id}/groups/${wire}`, { method: 'PUT', body: { name: input.name, game: input.game, position: current.position } });
    },

    async deleteGroup(communityId: Id, groupId: Id) {
      const origin = sameServer(communityId, groupId);
      await api.call(origin, `/communities/${untag(communityId).id}/groups/${untag(groupId).id}`, { method: 'DELETE' });
      // Its channels went with it.
      for (const [id, c] of channelCache) if (c.groupId === groupId) channelCache.delete(id);
    },
  };
  return live;
}

/** The live community service: what has landed, and `not_available` for the rest. */
export function liveCommunities(mock: CommunityService, live: ReturnType<typeof createCommunities>): CommunityService {
  return { ...notAvailable(mock), ...live };
}
