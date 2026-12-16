import { keepPreviousData, useInfiniteQuery, useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query';
import type { Channel, Id, Message } from '@/types/models';
import { services } from '@/services/container';
import { originOf } from '@/services/http/scopedId';

/**
 * Query hooks: the only place panels get server data. Keys are centralised so
 * realtime events (see app/realtime.ts) can invalidate precisely.
 */
export const qk = {
  me: (serverId?: Id) => ['me', serverId ?? 'primary'] as const,
  instances: ['instances'] as const,
  communities: ['communities'] as const,
  communityKinds: (serverId?: Id) => ['community-kinds', serverId ?? 'none'] as const,
  directMessages: (serverId: Id) => ['direct-messages-setting', serverId] as const,
  members: (c: Id) => ['members', c] as const,
  groups: (c: Id) => ['groups', c] as const,
  icon: (i: Id) => ['icon', i] as const,
  channels: (c: Id) => ['channels', c] as const,
  channel: (id: Id) => ['channel', id] as const,
  dms: ['dms'] as const,
  messages: (ch: Id) => ['messages', ch] as const,
  /** Under the channel's messages key, so realtime refreshes results too. */
  messageSearch: (ch: Id, q: string) => ['messages', ch, 'search', q] as const,
  rooms: (ch: Id) => ['rooms', ch] as const,
  users: (ids: Id[]) => ['users', [...ids].sort().join(',')] as const,
  live: (c?: Id) => ['live', c ?? 'all'] as const,
  /** Prefix of every calendar listing; `eventsIn` adds the window and channel. */
  events: ['events'] as const,
  eventsIn: (from: string, to: string, channelId?: Id) => ['events', from, to, channelId ?? 'all'] as const,
  availability: (channelId: Id, from: string) => ['availability', channelId, from] as const,
  docTree: (s?: Id) => ['docTree', s ?? 'all'] as const,
  doc: (id: Id) => ['doc', id] as const,
  revisions: (id: Id) => ['revisions', id] as const,
  comments: (id: Id) => ['comments', id] as const,
  posts: (channelId: Id) => ['posts', channelId] as const,
  page: (channelId: Id) => ['page', channelId] as const,
  permissions: (communityId: Id) => ['permissions', communityId] as const,
  threads: (ch: Id) => ['threads', ch] as const,
  forumSummaries: (c: Id) => ['forumSummaries', c] as const,
  tasks: (ch: Id | null) => ['tasks', ch ?? 'mine'] as const,
  polls: (ch: Id) => ['polls', ch] as const,
  form: (ch: Id) => ['form', ch] as const,
  thread: (id: Id) => ['thread', id] as const,
  topics: (ch: Id, page: number, tag: string | null = null) => ['topics', ch, page, tag] as const,
  topicPage: (id: Id, page: number) => ['topicPage', id, page] as const,
  file: (id: Id) => ['file', id] as const,
  media: (ch: Id, kind?: string) => ['media', ch, kind ?? 'all'] as const,
  servers: ['servers'] as const,
  capabilities: (serverId: Id) => ['capabilities', serverId] as const,
  account: (serverId: Id) => ['account', serverId] as const,
  sessions: (serverId: Id) => ['sessions', serverId] as const,
  listings: (q: object) => ['listings', q] as const,
  indexers: ['indexers'] as const,
  steam: ['steam'] as const,
  steamFriends: ['steamFriends'] as const,
  roles: (c: Id) => ['roles', c] as const,
  permissionCatalogue: (c: Id) => ['permissionCatalogue', c] as const,
  applications: (c: Id) => ['applications', c] as const,
  modLog: (c: Id) => ['modLog', c] as const,
  notifications: ['notifications'] as const,
};

export const useMe = (serverId?: Id) => useQuery({ queryKey: qk.me(serverId), queryFn: () => services().identity.me(serverId), staleTime: Infinity });
/** Me on the server that owns `entityId` (a tagged id), so "is this mine?" compares ids from one server. */
export const useMeFor = (entityId?: Id) => useMe(originOf(entityId));
export const useUsers = (ids: Id[]) => useQuery({ queryKey: qk.users(ids), queryFn: () => services().identity.getUsers(ids), enabled: ids.length > 0 });
export const useInstances = () => useQuery({ queryKey: qk.instances, queryFn: () => services().communities.listInstances() });
export const useServers = () => useQuery({ queryKey: qk.servers, queryFn: () => services().servers.list() });
export const useCapabilities = (serverId: Id | undefined) => useQuery({ queryKey: qk.capabilities(serverId ?? ''), queryFn: () => services().servers.capabilities(serverId ?? ''), enabled: !!serverId, staleTime: 60_000 });
export const useAccount = (serverId: Id) => useQuery({ queryKey: qk.account(serverId), queryFn: () => services().accounts.account(serverId) });
export const useDirectMessagesSetting = (serverId: Id) => useQuery({ queryKey: qk.directMessages(serverId), queryFn: () => services().accounts.directMessages(serverId) });
export const useAccountSessions = (serverId: Id) => useQuery({ queryKey: qk.sessions(serverId), queryFn: () => services().accounts.listSessions(serverId) });
export const useIndexers = () => useQuery({ queryKey: qk.indexers, queryFn: () => services().discovery.listIndexers() });
export const useSteamState = () => useQuery({ queryKey: qk.steam, queryFn: () => services().steam.state() });
export const useSteamFriends = (enabled: boolean) => useQuery({ queryKey: qk.steamFriends, queryFn: () => services().steam.friends(), enabled });
export const useCommunityKinds = (serverId: Id | undefined) =>
  useQuery({ queryKey: qk.communityKinds(serverId), queryFn: () => services().communities.listKinds(serverId!), enabled: !!serverId, retry: false });
export const useCommunities = () => useQuery({ queryKey: qk.communities, queryFn: () => services().communities.listMyCommunities() });
export const useGroups = (c: Id | null | undefined) => useQuery({ queryKey: qk.groups(c ?? ''), queryFn: () => services().communities.getGroups(c!), enabled: !!c });
/**
 * Single channels of community `c` that its fresh list no longer has were deleted (by me or anyone):
 * closed ones are dropped, open ones asked again so their panel says the channel is gone.
 */
function forgetGone(qc: QueryClient, c: Id, list: Channel[]) {
  const kept = new Set(list.map((ch) => ch.id));
  for (const [key, data] of qc.getQueriesData<Channel>({ queryKey: ['channel'] })) {
    if (!data || data.communityId !== c || kept.has(data.id)) continue;
    qc.removeQueries({ queryKey: key, exact: true, type: 'inactive' });
    void qc.invalidateQueries({ queryKey: key, exact: true });
  }
}
export function useChannels(c: Id) {
  const qc = useQueryClient();
  return useQuery({ queryKey: qk.channels(c), queryFn: async () => { const list = await services().communities.getChannels(c); forgetGone(qc, c, list); return list; } });
}
export const useChannel = (id: Id | undefined) => useQuery({ queryKey: qk.channel(id ?? ''), queryFn: () => services().communities.getChannel(id!), enabled: !!id });
export const useMembers = (c: Id) => useQuery({ queryKey: qk.members(c), queryFn: () => services().communities.listMembers(c), enabled: !!c });
export const useDirectChannels = () => useQuery({ queryKey: qk.dms, queryFn: () => services().communities.listDirectChannels() });
/** A channel's messages, oldest first, with older pages on demand (`hasNextPage`, `fetchNextPage`). */
export const useMessages = (ch: Id) => useInfiniteQuery({
  queryKey: qk.messages(ch),
  queryFn: ({ pageParam }) => services().messaging.listMessages(ch, pageParam),
  initialPageParam: undefined as string | undefined,
  getNextPageParam: (page) => page.nextCursor ?? undefined,
  // Pages come newest first (first page = newest); screens read them oldest first.
  select: (data): { items: Message[] } => ({ items: data.pages.flatMap((p) => p.items).reverse() }),
});

/** What a search box may send (API.md: 1–200 characters, one line); otherwise why not ('' = nothing typed). */
export function searchText(raw: string): { q: string } | { problem: string } {
  const q = raw.trim();
  if (!q) return { problem: '' };
  if (/[\r\n]/.test(q)) return { problem: 'Search text must be on one line.' };
  if (q.length > 200) return { problem: 'Search text can be at most 200 characters.' };
  return { q };
}

/** Server-side search in one channel; idle until the text is searchable. */
export function useMessageSearch(ch: Id, raw: string) {
  const text = searchText(raw);
  const q = 'q' in text ? text.q : '';
  // Earlier results stay on screen while the next search loads.
  return useQuery({ queryKey: qk.messageSearch(ch, q), queryFn: () => services().messaging.search(ch, q), enabled: q !== '', placeholderData: keepPreviousData });
}
export const useRooms = (ch: Id) => useQuery({ queryKey: qk.rooms(ch), queryFn: () => services().voiceDirectory.listRooms(ch) });
export const useLive = (c?: Id) => useQuery({ queryKey: qk.live(c), queryFn: () => services().streaming.listLive(c) });
/** Occurrences in a window (≤ 100 days), one channel's or all; calendars send no realtime events, so refresh each minute. */
export const useEvents = (range: { from: string; to: string }, channelId?: Id) => useQuery({ queryKey: qk.eventsIn(range.from, range.to, channelId), queryFn: () => services().calendar.listEvents(range, channelId), refetchInterval: 60_000 });
export const useAvailability = (channelId: Id, from: string, to: string) => useQuery({ queryKey: qk.availability(channelId, from), queryFn: () => services().calendar.getAvailability(channelId, from, to), enabled: !!channelId, refetchInterval: 60_000 });
/** A documents or blog channel's tree. Documents send no realtime events, so lists and pages refresh each minute. */
export const useDocTree = (channelId?: Id) => useQuery({ queryKey: qk.docTree(channelId), queryFn: () => services().documents.listTree(channelId!), enabled: !!channelId, refetchInterval: 60_000 });
/** A blog's published posts. `enabled: false` for editors, who read the whole tree instead. */
export const usePosts = (channelId: Id, { enabled = true }: { enabled?: boolean } = {}) => useQuery({ queryKey: qk.posts(channelId), queryFn: () => services().documents.listPosts(channelId), refetchInterval: 60_000, enabled });
export const useRevision = (id: Id, revision: number | null) => useQuery({ queryKey: [...qk.revisions(id), revision], queryFn: () => services().documents.getRevision(id, revision!), enabled: revision !== null });
export const useChannelPage = (channelId: Id) => useQuery({ queryKey: qk.page(channelId), queryFn: () => services().pages.getPage(channelId), refetchInterval: 60_000 });
/** My effective permissions in a community (`['*']` as its owner). */
export const useMyPermissions = (communityId: Id | null | undefined) => useQuery({ queryKey: qk.permissions(communityId ?? ''), queryFn: () => services().communities.getMyPermissions(communityId!), enabled: !!communityId, staleTime: 60_000 });
export const useDocContent = (id: Id) => useQuery({ queryKey: qk.doc(id), queryFn: () => services().documents.getContent(id), enabled: !!id, refetchInterval: 60_000 });
export const useRevisions = (id: Id) => useQuery({ queryKey: qk.revisions(id), queryFn: () => services().documents.listRevisions(id), enabled: !!id });
export const useDocComments = (id: Id) => useQuery({ queryKey: qk.comments(id), queryFn: () => services().documents.listComments(id), enabled: !!id, refetchInterval: 60_000 });
export const useMedia = (ch: Id, kind?: 'image' | 'video') => useQuery({ queryKey: qk.media(ch, kind), queryFn: () => services().files.listMedia(ch, kind) });
export const useForumSummaries = (communityId: Id | null | undefined) => useQuery({ queryKey: qk.forumSummaries(communityId ?? ''), queryFn: () => services().collaboration.getForumSummaries(communityId!), enabled: !!communityId, refetchInterval: 60_000 });
export const useThreads = (ch: Id) => useQuery({ queryKey: qk.threads(ch), queryFn: () => services().collaboration.listThreads(ch) });
export const useThread = (id: Id) => useQuery({ queryKey: qk.thread(id), queryFn: () => services().collaboration.getThread(id) });
/** A numbered page of a forum's topics (25 a page). */
export const useTopics = (ch: Id, page: number, tag: string | null = null) => useQuery({ queryKey: qk.topics(ch, page, tag), queryFn: () => services().collaboration.listTopics(ch, page, tag), placeholderData: keepPreviousData });
/** A numbered page of a topic's posts (20 a page), with its authors' stats. */
export const useTopicPage = (id: Id, page: number) => useQuery({ queryKey: qk.topicPage(id, page), queryFn: () => services().collaboration.getTopicPage(id, page), placeholderData: keepPreviousData });
export const useTasks = (ch: Id | null) => useQuery({ queryKey: qk.tasks(ch), queryFn: () => services().collaboration.listTasks(ch), refetchInterval: 30_000 });
export const usePolls = (ch: Id) => useQuery({ queryKey: qk.polls(ch), queryFn: () => services().collaboration.listPolls(ch), refetchInterval: 30_000 });
export const useForm = (ch: Id) => useQuery({ queryKey: qk.form(ch), queryFn: () => services().collaboration.getForm(ch) });
/** The newest notifications per server (the bell, the overview); `all` reads every page (the full list). */
export const useNotifications = (all = false) => useQuery({ queryKey: [...qk.notifications, all ? 'all' : 'newest'], queryFn: () => services().notifications.list(all ? { all } : undefined) });
export const useRoles = (c: Id) => useQuery({ queryKey: qk.roles(c), queryFn: () => services().administration.listRoles(c) });
/** The permissions a role can hold on this community's server; they change only with the server. */
export const usePermissionCatalogue = (c: Id) => useQuery({ queryKey: qk.permissionCatalogue(c), queryFn: () => services().administration.listPermissions(c), staleTime: 10 * 60_000 }); // changes only when the server is upgraded
export const useApplications = (c: Id) => useQuery({ queryKey: qk.applications(c), queryFn: () => services().administration.listApplications(c) });
export const useModLog = (c: Id) => useQuery({ queryKey: qk.modLog(c), queryFn: () => services().administration.moderationLog(c) });
