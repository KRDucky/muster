import type {
  AppNotification, Attachment, Availability, Emote, FormDefinition, FormField, FormResponse, CalendarEvent, EventInput, Category, Channel, ChannelType, Community, CommunityKind, DocumentComment, DocumentContent,
  ChannelPage, DocumentNode, DocumentRevision, DocumentRevisionContent, DocumentStatus, RulesAcceptance, ForumBoardData, ForumPost, ForumPostLocation, ForumThread, ForumTopicPage, TopicListing, GameGroup, Id, Instance, LiveStream, MemberApplication, Message, MessageMarkup,
  MediaItem, ModerationLogEntry, MyRsvp, Poll, StorageUse, Role, RsvpChoice, RsvpLists, TaskItem, User, VoiceRoom,
} from '@/types/models';
import type { RegistrationPolicy, ServerCapabilities, ServerConnectionState } from '@/types/capabilities';
import type { DevicePlatform } from '@/lib/addresses';
import type { VoiceProfileId } from './media';

/**
 * Typed service contracts. The UI only talks to these interfaces.
 * Mock implementations live in src/mocks; REST/WebSocket implementations will replace them.
 * Every method maps 1:1 to a planned backend endpoint (see docs/INTEGRATION.md).
 * Data services are scoped to one server; the HTTP adapter routes each call to the
 * server that owns the entity. Identities are scoped to their own server.
 */

export interface Page<T> { items: T[]; nextCursor: string | null }

export interface IdentityService {
  /** Me on one server: `serverId`, or the primary signed-in server. Each server has its own account. */
  me(serverId?: Id): Promise<User>;
  getUsers(ids: Id[]): Promise<User[]>;
  setPresence(p: User['presence']): Promise<void>;
}

export interface CommunityService {
  /** Sets the community's voice quality limit (owner or Manage community). */
  setVoiceQuality(communityId: Id, preset: VoiceProfileId): Promise<Community>;
  listInstances(): Promise<Instance[]>;
  listMyCommunities(): Promise<Community[]>;
  getGroups(communityId: Id): Promise<GameGroup[]>;
  getChannels(communityId: Id): Promise<Channel[]>;
  getChannel(channelId: Id): Promise<Channel>;
  /** My conversations on every signed-in server, newest first per server. */
  listDirectChannels(): Promise<Channel[]>;
  /** The conversation with `userId` on `serverId`: the existing one, or a new one. */
  openDirect(serverId: Id, userId: Id): Promise<Channel>;
  listMembers(communityId: Id): Promise<User[]>;
  /** My effective permissions in a community; `['*']` when I own it. */
  getMyPermissions(communityId: Id): Promise<string[]>;
  markRead(channelId: Id): Promise<void>;
  /** A new community on `serverId`, owned by me there. */
  createCommunity(serverId: Id, input: { name: string; tag: string; description: string; kind?: string }): Promise<Community>;
  /** The starter kinds a server can lay a new community out as. */
  listKinds(serverId: Id): Promise<CommunityKind[]>;
  /** An invite to share: the code, and the link that names its server. */
  createInvite(communityId: Id, input: { maxUses: number; expiresInHours: number }): Promise<{ link: string; code: string }>;
  /** What an invite is for, read before signing in (`GET /invites/{code}`); `invite_invalid` if unknown. */
  previewInvite(serverId: Id, code: string): Promise<InvitePreview>;
  /** Joins with an invite link (its server) or a bare code (on `serverId`). */
  joinByInvite(input: string, serverId?: Id): Promise<Community>;
  /** Leaves a community; the owner can't (`POST /communities/{id}/leave`). */
  leaveCommunity(communityId: Id): Promise<void>;
  // Structure (owner). `groupId`/`categoryId` may be the navigator's pseudo ids ("Community", "Channels").
  createChannel(communityId: Id, input: NewChannelInput): Promise<Channel>;
  /** Changes only what `patch` names; the rest of the channel is kept. */
  updateChannel(communityId: Id, channelId: Id, patch: ChannelPatch): Promise<Channel>;
  deleteChannel(communityId: Id, channelId: Id): Promise<void>;
  createCategory(communityId: Id, input: { name: string; groupId: Id | null }): Promise<Category>;
  renameCategory(communityId: Id, categoryId: Id, name: string): Promise<void>;
  /** Sets a category's place among its siblings, keeping its name. */
  moveCategory(communityId: Id, categoryId: Id, position: number): Promise<void>;
  deleteCategory(communityId: Id, categoryId: Id): Promise<void>;
  createGroup(communityId: Id, input: { name: string; game: string | null }): Promise<GameGroup>;
  updateGroup(communityId: Id, groupId: Id, input: { name: string; game: string | null }): Promise<void>;
  deleteGroup(communityId: Id, groupId: Id): Promise<void>;
}

export interface NewChannelInput { name: string; type: ChannelType; groupId: Id | null; categoryId: Id | null; topic?: string }
/** `voiceQuality`: voice and stream channels only; null uses the community's. Left out, the server keeps it. */
export interface ChannelPatch { name?: string; topic?: string; categoryId?: Id | null; archived?: boolean; position?: number; voiceQuality?: VoiceProfileId | null }

/** A measured connection to one server (`servers.testConnection`). */
export interface ConnectionTest { uploadKbps: number; rttMs: number; testedAt: string }

export interface MessagingService {
  /** Newest first; `cursor` is the previous page's `nextCursor`, for older messages. */
  listMessages(channelId: Id, cursor?: string): Promise<Page<Message>>;
  /** `attachmentIds`: files uploaded to this channel with `files.upload` (at most 10); the body may then be empty. */
  /** `idempotencyKey`: the same for every try of one message, so a resend after a lost answer is not posted twice. */
  send(channelId: Id, body: string, opts?: { replyToId?: Id; markup?: Message['markup']; attachmentIds?: Id[]; idempotencyKey?: string }): Promise<Message>;
  edit(messageId: Id, body: string): Promise<Message>;
  remove(messageId: Id): Promise<void>;
  /** Adds (`on`) or removes my reaction; never a blind toggle, so a retry cannot undo itself. */
  setReaction(messageId: Id, emoji: string, on: boolean): Promise<Message>;
  setPinned(messageId: Id, pinned: boolean): Promise<Message>;
  search(channelId: Id, query: string): Promise<Message[]>;
  /** Says I am writing in the channel (others see a typing indicator). */
  typing(channelId: Id): Promise<void>;
}

/** Whose icon: the community's, or one of its game groups'. */
export interface IconTarget { communityId: Id; groupId?: Id }

/** Files, media galleries and custom emotes (API.md "Files and attachments", "Emotes"). Files need the session, so they are fetched, not linked. */
export interface FilesService {
  /** Uploads a file to a channel, to be sent with a message within a day. */
  upload(channelId: Id, file: File): Promise<Attachment>;
  download(fileId: Id): Promise<Blob>;
  storage(communityId: Id): Promise<StorageUse>;
  /** A media channel's sent images and videos, newest first. */
  listMedia(channelId: Id, kind?: 'image' | 'video'): Promise<MediaItem[]>;
  listEmotes(communityId: Id): Promise<Emote[]>;
  emoteImage(emoteId: Id): Promise<Blob>;
  addEmote(communityId: Id, name: string, image: File): Promise<Emote>;
  renameEmote(emoteId: Id, name: string): Promise<Emote>;
  deleteEmote(emoteId: Id): Promise<void>;
  /** A community's or game group's custom icon (API.md "Icons"). */
  iconImage(iconId: Id): Promise<Blob>;
  /** Sets the icon, replacing any; resolves to its id. */
  setIcon(target: IconTarget, image: File): Promise<Id>;
  removeIcon(target: IconTarget): Promise<void>;
}

export interface VoiceDirectoryService {
  listRooms(channelId: Id): Promise<VoiceRoom[]>;
  createTemporaryRoom(channelId: Id, name: string): Promise<VoiceRoom>;
}

export interface StreamingService {
  listLive(communityId?: Id): Promise<LiveStream[]>;
  getIngest(channelId: Id, provider: LiveStream['provider']): Promise<{ serverUrl: string; streamKey: string }>;
}

export interface CalendarService {
  /** Occurrences overlapping `[from, to)` (at most 100 days): one calendar channel's, or (no channel) all I can see on every signed-in server. */
  listEvents(range: { from: string; to: string }, channelId?: Id): Promise<CalendarEvent[]>;
  /** In a calendar channel (I host it), or a personal event on `serverId`. */
  createEvent(target: { channelId: Id } | { serverId: string }, input: EventInput): Promise<void>;
  /** Changes the whole series; `recurrence: null` stops repeats, `participantLimit: null` removes the limit. */
  updateEvent(id: Id, patch: Partial<EventInput>): Promise<void>;
  deleteEvent(id: Id): Promise<void>;
  /** My answer to one occurrence (its `occurrenceStart`). */
  setRsvp(id: Id, occurrence: string, status: RsvpChoice): Promise<{ myRsvp: MyRsvp; myWaitlistPosition: number | null }>;
  listRsvps(id: Id, occurrence: string): Promise<RsvpLists>;
  listAttendance(id: Id, occurrence: string): Promise<Id[]>;
  setAttendance(id: Id, occurrence: string, userId: Id, attended: boolean): Promise<void>;
  /** An iCalendar file of events on one server. */
  exportIcs(ids: Id[]): Promise<string>;
  getAvailability(channelId: Id, from: string, to: string): Promise<Availability>;
  /** Marks my hours (UTC hour starts, 1–168) free or not. */
  setAvailability(channelId: Id, hours: string[], available: boolean): Promise<void>;
}

export interface DocumentService {
  /** Every document of a documents or blog channel I may see (readers: published only). */
  listTree(channelId: Id): Promise<DocumentNode[]>;
  /** A blog's published posts, newest first. */
  listPosts(channelId: Id): Promise<DocumentNode[]>;
  /** One document; its `spaceId` is the channel it lives in. */
  getDocument(docId: Id): Promise<DocumentNode>;
  createDocument(channelId: Id, input: { title: string; parentId?: Id | null; markdown?: string }): Promise<DocumentNode>;
  /** `parentId: null` moves it to the top level. */
  updateDocument(docId: Id, patch: { title?: string; parentId?: Id | null; status?: DocumentStatus; position?: number }): Promise<DocumentNode>;
  publish(docId: Id): Promise<DocumentNode>;
  /** Deletes the documents below it too. */
  deleteDocument(docId: Id): Promise<void>;
  getContent(docId: Id): Promise<DocumentContent>;
  /** Refused with `revision_conflict` when `baseRevision` is no longer current. */
  save(docId: Id, markdown: string, baseRevision: number, note?: string): Promise<DocumentContent>;
  listRevisions(docId: Id): Promise<DocumentRevision[]>;
  getRevision(docId: Id, revision: number): Promise<DocumentRevisionContent>;
  restoreRevision(docId: Id, revision: number): Promise<DocumentContent>;
  listComments(docId: Id): Promise<DocumentComment[]>;
  addComment(docId: Id, anchor: string, body: string): Promise<DocumentComment>;
  editComment(commentId: Id, body: string): Promise<DocumentComment>;
  deleteComment(commentId: Id): Promise<void>;
}

/** Welcome and rules channels' pages (API.md "Channel pages"). */
export interface PagesService {
  getPage(channelId: Id): Promise<ChannelPage>;
  savePage(channelId: Id, markdown: string, baseRevision: number): Promise<ChannelPage>;
  acceptRules(channelId: Id, revision: number): Promise<void>;
  listAcceptances(channelId: Id): Promise<RulesAcceptance[]>;
}

/** A task's editable fields. */
export interface TaskInput { title: string; assigneeId?: Id | null; due?: string | null; priority?: TaskItem['priority'] }

export interface CollaborationService {
  listThreads(channelId: Id): Promise<ForumThread[]>;
  /** The community's forum board: each forum channel the member can view, with counts, its latest thread and unread; and the newest member. */
  getForumSummaries(communityId: Id): Promise<ForumBoardData>;
  /** Page `page` (from 1) of a forum's topics, 25 a page, pinned first; with `tag`, only topics carrying it (across every page). */
  listTopics(channelId: Id, page: number, tag?: string | null): Promise<TopicListing>;
  /** Page `page` (from 1) of a topic's posts, 20 a page by number, with their authors' stats. */
  getTopicPage(threadId: Id, page: number): Promise<ForumTopicPage>;
  /** I've read the topic up to post `number`; markers only move forward. */
  markTopicRead(threadId: Id, number: number): Promise<void>;
  /** Marks every topic I can see in the community-wide forums (`groupId` null or the base group) or a game group's read. */
  markForumAreaRead(communityId: Id, groupId: Id | null): Promise<void>;
  /** Where a forum post is, for links and notifications. */
  locatePost(postId: Id): Promise<ForumPostLocation>;
  getThread(threadId: Id): Promise<{ thread: ForumThread; posts: ForumPost[] }>;
  reply(threadId: Id, body: string, opts?: { replyToId?: Id; markup?: MessageMarkup }): Promise<ForumPost>;
  createThread(channelId: Id, input: { title: string; tags: string[]; body: string }): Promise<ForumThread>;
  /** The author or a moderator changes title and tags; moderators pin and lock (API.md "Forums"). */
  updateThread(threadId: Id, patch: { title?: string; tags?: string[]; pinned?: boolean; locked?: boolean }): Promise<ForumThread>;
  /** Deletes the thread with all its posts. */
  deleteThread(threadId: Id): Promise<void>;
  /** A list channel's tasks, or (`null`) my personal tasks and those assigned to me on every signed-in server. */
  listTasks(channelId: Id | null): Promise<TaskItem[]>;
  /** In a list channel, or (`null`) a personal task on `serverId`. */
  createTask(channelId: Id | null, input: TaskInput, serverId?: string): Promise<TaskItem>;
  updateTask(id: Id, patch: Partial<TaskInput & { done: boolean }>): Promise<TaskItem>;
  deleteTask(id: Id): Promise<void>;
  listPolls(channelId: Id): Promise<Poll[]>;
  createPoll(channelId: Id, input: { question: string; options: string[]; closesAt?: string | null }): Promise<Poll>;
  /** My vote, an index into the options, replacing any earlier one; `null` withdraws it. */
  vote(pollId: Id, optionIndex: number | null): Promise<Poll>;
  closePoll(pollId: Id): Promise<Poll>;
  deletePoll(pollId: Id): Promise<void>;
  /** The channel's form, or `null` until one is saved. */
  getForm(channelId: Id): Promise<FormDefinition | null>;
  saveForm(channelId: Id, input: { title: string; description: string; fields: FormField[] }): Promise<FormDefinition>;
  /** Saves my response, replacing an earlier one; refusals name fields as `answers.<field id>`. */
  submitForm(channelId: Id, answers: Record<string, string>): Promise<FormDefinition>;
  listResponses(channelId: Id): Promise<FormResponse[]>;
  decideResponse(responseId: Id, decision: 'approve' | 'deny'): Promise<void>;
}

// ---------- discovery (optional, independent indexers; no central infrastructure) ----------

export interface DirectoryListing {
  id: Id; host: string; name: string; description: string;
  games: string[]; tags: string[]; language: string; region: string;
  recruiting: boolean; registration: RegistrationPolicy;
  /** null = the operator does not publish this number. */
  memberCount: number | null;
  /** 'unknown' = the client has not contacted the server (live indexer listings). */
  status: 'online' | 'offline' | 'unknown'; latencyMs: number | null;
  /** The indexer confirmed domain control. Not a security review. */
  verifiedListing: boolean;
  indexer: string; serverVersion: string;
}
export interface Indexer { id: Id; host: string; name: string; enabled: boolean }
/** Filters every indexer understands (API.md "Discovery indexer"). `language` is a code: `en` matches `en` and `en-GB`. */
export interface DirectoryQuery { text?: string; game?: string; language?: string; registration?: RegistrationPolicy; recruitingOnly?: boolean }
export type ProbeResult =
  | { kind: 'ok'; host: string; name: string; version: string; registration: RegistrationPolicy }
  | { kind: 'incompatible'; host: string; version: string }
  | { kind: 'unreachable'; host: string }
  | { kind: 'invalid'; input: string };

export interface DiscoveryService {
  listIndexers(): Promise<Indexer[]>;
  addIndexer(host: string): Promise<Indexer>;
  setIndexerEnabled(id: Id, enabled: boolean): Promise<void>;
  removeIndexer(id: Id): Promise<void>;
  search(q: DirectoryQuery): Promise<DirectoryListing[]>;
  /** Direct probe of a hostname or URL. Never goes through an indexer. */
  probe(hostOrUrl: string): Promise<ProbeResult>;
}

// ---------- per-server connections and accounts ----------

export interface ServerAccount {
  serverId: Id;
  userId: Id;
  displayName: string;
  username: string;
  /** `/auth/me` does not return it; `null` until a profile endpoint does. */
  email: string | null;
  twoFactor: boolean;
  /** Shows the "Server admin" link to `/admin`. */
  isInstanceAdmin: boolean;
}

/** One of the caller's own sessions. `address` is already masked by the service; a raw address never reaches the UI. */
export interface AccountSession {
  id: Id;
  device: string;
  platform: DevicePlatform;
  /** Untrusted text as sent at sign-in; show it only as plain text (tooltip). */
  userAgent: string | null;
  address: string | null;
  createdAt: string;
  lastUsedAt: string;
  expiresAt: string;
  current: boolean;
}

/** A server error as the API reports it: branch on `code`, show `message` as plain text. */
export interface ApiProblem { code: string; message: string; status?: number; fields?: Record<string, string> }

export interface SignInInput { username: string; password: string; /** TOTP or recovery code; repeat the same request with it. */ twoFactorCode?: string }
export interface RegisterInput { username: string; displayName: string; password: string; email?: string; inviteCode?: string; message?: string }

export type SignInResult =
  | { kind: 'ok'; account: ServerAccount }
  /** Correct password; ask for a code and call `signIn` again with `twoFactorCode`. There is no intermediate token. */
  | { kind: 'two-factor' }
  /** Correct password, but an administrator has not approved the account yet. */
  | { kind: 'pending' }
  | { kind: 'error'; problem: ApiProblem };
export type RegisterResult = { kind: 'ok'; account: ServerAccount } | { kind: 'pending' } | { kind: 'error'; problem: ApiProblem };

export interface ServerConnectionService {
  list(): Promise<Instance[]>;
  /** Adds a probed server to the local list. Does not create an account. */
  remember(host: string): Promise<Instance>;
  forget(serverId: Id): Promise<void>;
  state(serverId: Id): ServerConnectionState;
  subscribe(cb: (serverId: Id, state: ServerConnectionState) => void): () => void;
  connect(serverId: Id): Promise<ServerConnectionState>;
  disconnect(serverId: Id): Promise<void>;
  capabilities(serverId: Id): Promise<ServerCapabilities>;
  setTrusted(serverId: Id, trusted: boolean): Promise<void>; // local only
  /** Local only. The primary server is always listed first, as a favorite, whatever its flag. */
  setFavorite(serverId: Id, favorite: boolean): Promise<void>;
  /** Measures upload rate and round trip to the server, for recommending a voice quality. */
  testConnection(serverId: Id): Promise<ConnectionTest>;
}

export interface AccountService {
  signIn(serverId: Id, input: SignInInput): Promise<SignInResult>;
  /** Registering never signs in by itself; on `active` the service signs in with the same password next. */
  register(serverId: Id, input: RegisterInput): Promise<RegisterResult>;
  signOut(serverId: Id): Promise<void>;
  account(serverId: Id): Promise<ServerAccount | null>;
  listSessions(serverId: Id): Promise<AccountSession[]>;
  revokeSession(serverId: Id, sessionId: Id): Promise<void>;
  /** Signs out every session of this account except the current one. */
  revokeOtherSessions(serverId: Id): Promise<void>;
  /** Whether others may start new conversations with me on this server (existing ones always open). */
  directMessages(serverId: Id): Promise<{ acceptNew: boolean }>;
  setDirectMessages(serverId: Id, acceptNew: boolean): Promise<void>;
}

// ---------- Steam (optional; conversations are never merged with Muster) ----------

export type SteamState = 'not-installed' | 'disconnected' | 'connected' | 'unauthorized' | 'unsupported';
export interface SteamFriend { steamId: string; name: string; status: 'online' | 'away' | 'in-game' | 'offline'; game: string | null; joinable: boolean }
export interface SteamService {
  state(): Promise<SteamState>;
  /** OpenID sign-in in the system browser. */
  connect(): Promise<SteamState>;
  disconnect(): Promise<void>;
  friends(): Promise<SteamFriend[]>;
  joinGame(steamId: string): Promise<void>;
  invite(steamId: string): Promise<void>;
}

/** A permission a role can hold; `channelScoped` ones may be in group roles and overrides. */
export interface PermissionInfo { name: string; description: string; channelScoped: boolean }
/** What a role is made of; `color` other than `#rrggbb` means none. */
export interface RoleInput { name: string; color: string; permissions: string[] }

export interface AdministrationService {
  listRoles(communityId: Id): Promise<Role[]>;
  /** Every permission a role can hold, from the server (`GET /permissions`). */
  listPermissions(communityId: Id): Promise<PermissionInfo[]>;
  /** A new role just above the default one; `groupId` makes a group role (channel permissions only). */
  createRole(communityId: Id, input: RoleInput & { groupId?: Id | null }): Promise<Role>;
  /** Replaces name, colour and permissions and moves the role to `position` (0 is the default role). */
  updateRole(communityId: Id, roleId: Id, input: RoleInput & { position: number }): Promise<Role>;
  /** A copy just above the default role, with the source's colour, permissions and group. */
  cloneRole(communityId: Id, roleId: Id): Promise<Role>;
  /** Members lose the role. The server refuses the default role and roles at or above your own. */
  deleteRole(communityId: Id, roleId: Id): Promise<void>;
  listApplications(communityId: Id): Promise<MemberApplication[]>;
  /** Approves or denies; the server answers with nothing, so the list is fetched again to see it. */
  decideApplication(id: Id, decision: 'approved' | 'denied'): Promise<void>;
  moderationLog(communityId: Id): Promise<ModerationLogEntry[]>;
  kick(communityId: Id, userId: Id, reason: string): Promise<void>;
  ban(communityId: Id, userId: Id, reason: string): Promise<void>;
  unban(communityId: Id, userId: Id): Promise<void>;
  archiveChannel(communityId: Id, channelId: Id, archived: boolean): Promise<void>;
  /** Builds categories, channels and roles from a discord.new link, on the community's server. */
  importDiscordTemplate(communityId: Id, url: string): Promise<{ categories: number; channels: number; roles: number }>;
}

export interface NotificationService {
  /** The newest page per server; `all` reads every page (the full list). */
  list(options?: { all?: boolean }): Promise<AppNotification[]>;
  markRead(ids: Id[], read: boolean): Promise<void>;
  snooze(id: Id, until: string): Promise<void>;
}

/** Push channel for server events (one WebSocket per connected server in production). */
export type RealtimeEvent =
  | { type: 'message.created'; message: Message }
  | { type: 'message.updated'; message: Message }
  | { type: 'message.deleted'; messageId: Id; channelId: Id }
  /** Someone is writing in a channel (API.md "Typing"). */
  | { type: 'typing.started'; channelId: Id; userId: Id }
  /** My read position moved, on this or another device (API.md "Unread"). */
  | { type: 'channel.read'; channelId: Id; lastReadId: Id }
  | { type: 'presence.changed'; userId: Id; presence: User['presence'] }
  /** Someone joined, left, or (un)muted in a voice channel (API.md "Voice"). */
  | { type: 'voice.joined' | 'voice.updated' | 'voice.left'; communityId: Id; channelId: Id; userId: Id }
  | { type: 'notification.created'; notification: AppNotification }
  /** A forum thread was started or changed (title, tags, pinned, locked); replies come as `message.created` with `threadId`. */
  | { type: 'forum.thread.created' | 'forum.thread.updated'; thread: ForumThread }
  | { type: 'forum.thread.deleted'; threadId: Id; channelId: Id }
  | { type: 'connection.state'; state: ConnectionState };

export type ConnectionState = 'online' | 'reconnecting' | 'offline';

export interface RealtimeService {
  subscribe(listener: (e: RealtimeEvent) => void): () => void;
  state(): ConnectionState;
}

export interface Services {
  identity: IdentityService;
  communities: CommunityService;
  messaging: MessagingService;
  voiceDirectory: VoiceDirectoryService;
  streaming: StreamingService;
  calendar: CalendarService;
  documents: DocumentService;
  pages: PagesService;
  collaboration: CollaborationService;
  discovery: DiscoveryService;
  servers: ServerConnectionService;
  accounts: AccountService;
  steam: SteamService;
  administration: AdministrationService;
  notifications: NotificationService;
  files: FilesService;
  realtime: RealtimeService;
}

/** An invite as its page shows it before anyone signs in. */
export interface InvitePreview { communityName: string; communityTag: string; serverName: string; registration: string; usable: boolean }
