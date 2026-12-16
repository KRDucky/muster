import type { VoiceProfileId } from '@/services/media';
// Application domain models. These mirror the planned REST/WebSocket payloads
// from the Rust backend. Keep them serialisable (no functions, no Dates: ISO strings).

export type Id = string;
export type IsoDateTime = string;

export type Presence = 'online' | 'idle' | 'dnd' | 'offline' | 'invisible';
/**
 * An independently hosted Muster server. Each one owns its own accounts, permissions and data;
 * there is no cross-server identity. The client keeps one authenticated connection per server.
 */
export interface Instance {
  id: Id;
  host: string; // e.g. "opsnet.eu"
  name: string;
  region: string;
  version: string;
  latencyMs: number | null;
  communityCount: number;
  userCount: number;
  /** Local, per-device mark set by the user. Never a security claim. */
  trustedByUser: boolean;
  /** Local, per-device: listed before other servers. */
  favorite: boolean;
  /** The server this web build is served by: always first, always a favorite, never removed. */
  primary?: boolean;
}

export interface User {
  id: Id;
  handle: string; // local part, e.g. "kestrel"
  instanceHost: string; // the server this account lives on
  displayName: string;
  presence: Presence;
  activity: string | null; // e.g. "Playing Star Citizen"
}

export type RecruitmentStatus = 'open' | 'application' | 'closed';

export interface Community {
  id: Id;
  instanceId: Id;
  name: string;
  tag: string; // 2-letter badge
  description: string;
  memberCount: number;
  /** null when the server hasn't said (live lists don't carry presence). */
  onlineCount: number | null;
  myRole: string | null; // null when not a member
  recruitment: RecruitmentStatus;
  /** Custom icon (fetched with the session); none = initials. */
  iconId?: Id | null;
  games: string[];
  language: string;
  region: string;
  featured: boolean;
  affiliatedCommunityIds: Id[];
  /** The voice quality limit for the community's voice and stream channels. */
  voiceQuality: VoiceProfileId;
}

/** Independently organised subdivision of a community with its own channels, roles and members. */
export interface GameGroup {
  id: Id;
  communityId: Id;
  name: string;
  game: string | null; // null = community-wide
  /** Custom icon (fetched with the session); none = initials. */
  iconId?: Id | null;
  categories: Category[];
}

export interface Category {
  id: Id;
  name: string;
  channelIds: Id[];
}

export const CHANNEL_TYPES = [
  'text', 'announcement', 'forum', 'voice', 'stream', 'welcome', 'rules', 'calendar',
  'scheduling', 'application', 'form', 'poll', 'blog', 'media', 'list', 'documents',
  'dm', 'group-dm', 'net',
] as const;
export type ChannelType = (typeof CHANNEL_TYPES)[number];

/** A starter layout a new community can begin with (`GET /communities/kinds`). */
export interface CommunityKind {
  id: string;
  name: string;
  summary: string;
  categories: { name: string; channels: { type: ChannelType; name: string }[] }[];
}

export interface Channel {
  id: Id;
  type: ChannelType;
  name: string;
  topic: string;
  communityId: Id | null; // null for DMs
  groupId: Id | null;
  categoryId: Id | null;
  archived: boolean;
  unreadCount: number;
  mentionCount: number;
  participantIds?: Id[]; // DMs
  /** Voice and stream channels: their own voice quality limit; null uses the community's. */
  voiceQuality?: VoiceProfileId | null;
}

export interface Reaction { emoji: string; count: number; byMe: boolean }
export interface Attachment { id: Id; name: string; sizeBytes: number; kind: 'image' | 'video' | 'file'; url: string }
/** A sent image or video in a media channel's gallery (API.md "Media channels"). */
export interface MediaItem extends Attachment { messageId: Id; authorId: Id | null; createdAt: IsoDateTime }
/** A community's custom emote, written `:name:` (API.md "Emotes"). The image is fetched with the session. */
export interface Emote { id: Id; communityId: Id; name: string; animated: boolean }
/** A community's file and emote storage (API.md "Files and attachments", Limits). */
export interface StorageUse { usedBytes: number; quotaBytes: number; maxUploadBytes: number }
export interface LinkEmbed { url: string; title: string; host: string; description: string; internalDocId?: Id }

export type MessageMarkup = 'markdown' | 'bbcode';

export interface Message {
  id: Id;
  channelId: Id;
  /** `null` for a deleted account, a webhook or an automation (see `authorName`). */
  authorId: Id | null;
  /** Who posted it when no account did: a webhook's or an automation's name. */
  authorName?: string;
  body: string;
  markup: MessageMarkup;
  createdAt: IsoDateTime;
  editedAt: IsoDateTime | null;
  replyToId: Id | null;
  /** The forum thread a post belongs to (API.md "Forums"); absent or `null` for chat. */
  threadId?: Id | null;
  threadReplyCount: number;
  pinned: boolean;
  reactions: Reaction[];
  attachments: Attachment[];
  embeds: LinkEmbed[];
}

export interface VoiceRoom {
  id: Id;
  channelId: Id;
  name: string;
  participantIds: Id[];
  limit: number | null;
  temporary: boolean;
  requiredRole: string | null;
  prioritySpeakerIds: Id[];
}

export type StreamMethod = 'external' | 'p2p' | 'relay';
export type StreamProvider = 'twitch' | 'youtube' | 'kick' | 'owncast' | 'p2p' | 'relay';

export interface LiveStream {
  id: Id;
  title: string;
  broadcasterId: Id;
  communityId: Id;
  channelId: Id | null;
  method: StreamMethod;
  provider: StreamProvider;
  /** External embeds are public on their platform regardless of channel permissions. */
  publicOnProvider: boolean;
  embedUrl: string | null;
  viewerCount: number;
  game: string;
  startedAt: IsoDateTime;
}

/** My answer to one occurrence; `waitlisted` = I chose going past the participant limit. */
export type MyRsvp = 'going' | 'waitlisted' | 'maybe' | 'declined' | null;
/** What I can choose; `null` withdraws my answer. */
export type RsvpChoice = 'going' | 'maybe' | 'declined' | null;
/** How a series repeats (API.md "Calendar"): at the same local time in the event's time zone. `null` = once. */
export type Recurrence = { frequency: 'daily' | 'weekly' | 'monthly'; interval: number; until: IsoDateTime | null; count: number | null } | null;

/** An event series' editable fields. `start` is the first occurrence; `timeZone` an IANA name. */
export interface EventInput {
  title: string;
  description: string;
  location: string;
  start: IsoDateTime;
  durationMinutes: number;
  timeZone: string;
  recurrence: Recurrence;
  participantLimit: number | null;
}

/** One occurrence of an event series, with its answers. `channelId`/`communityId` null = a personal event. */
export interface CalendarEvent extends EventInput {
  id: Id;
  channelId: Id | null;
  communityId: Id | null;
  /** null once the host's account is gone. */
  hostId: Id | null;
  occurrenceStart: IsoDateTime;
  occurrenceEnd: IsoDateTime;
  goingCount: number;
  maybeCount: number;
  waitlistCount: number;
  myRsvp: MyRsvp;
  /** On the waitlist: 1 = next in line. */
  myWaitlistPosition: number | null;
}

export interface RsvpLists { going: Id[]; waitlist: Id[]; maybe: Id[]; declined: Id[] }

/** A scheduling channel's free hours: only how many, never who. Each `hour` is a UTC hour start. */
export interface Availability { memberCount: number; slots: { hour: IsoDateTime; availableCount: number; mine: boolean }[] }

export type DocumentStatus = 'draft' | 'published';
export interface DocumentNode {
  id: Id;
  spaceId: Id; // the documents (or blog) channel
  /** `null` at the top level, and for a reader when the parent is a draft they cannot see. */
  parentId: Id | null;
  title: string;
  status: DocumentStatus;
  revision: number;
  /** Order among its siblings (same parent), lowest first; the server's tree list is already in this order. */
  position: number;
  updatedAt: IsoDateTime;
  /** When first published; kept if it is made a draft and published again. */
  publishedAt: IsoDateTime | null;
}
export interface DocumentContent { id: Id; markdown: string; revision: number }
/** `authorId` is `null` once the author's account is deleted. */
export interface DocumentRevision { revision: number; authorId: Id | null; createdAt: IsoDateTime; note: string }
export interface DocumentRevisionContent extends DocumentRevision { markdown: string }
/** `anchor` quotes the text it refers to ('' for the whole document). */
export interface DocumentComment { id: Id; authorId: Id | null; anchor: string; body: string; createdAt: IsoDateTime }
/** A welcome or rules channel's page; `revision` 0 = never written. `acceptedRevision` only in rules channels. */
export interface ChannelPage { channelId: Id; markdown: string; revision: number; updatedAt: IsoDateTime | null; acceptedRevision?: number | null }
export interface RulesAcceptance { userId: Id; revision: number; acceptedAt: IsoDateTime }

/**
 * One forum channel on a community's forum board (Guilded style: groups and categories are its areas and sections).
 * `latestThread.authorId` is `null` once the author's account is deleted.
 */
export interface ForumSummary {
  channelId: Id; archived: boolean; threadCount: number; postCount: number; lastActivityAt: IsoDateTime | null;
  latestThread: { id: Id; title: string; authorId: Id | null; lastActivityAt: IsoDateTime } | null;
  /** Whether any of its topics has posts I haven't read. */
  unread: boolean;
}
/** A forum area's board: its forums, and the community's newest member. */
export interface ForumBoardData { forums: ForumSummary[]; newestMemberId: Id | null }
/** One numbered page of a listing. */
export interface Paged<T> { items: T[]; page: number; pageCount: number; total: number }
/** A numbered page of a forum's topics, and every tag used in the forum (the filter's choices, whatever the filter). */
export interface TopicListing extends Paged<ForumTopic> { tags: string[] }
/** `authorId` is `null` once the author's account is deleted. */
export interface ForumThread { id: Id; channelId: Id; title: string; tags: string[]; authorId: Id | null; replyCount: number; lastActivityAt: IsoDateTime; pinned: boolean; locked: boolean }
/**
 * A topic as its card shows it: the thread, the opening post's first line, who replied, and what I haven't read.
 * `firstUnreadNumber` and `firstUnreadPage` (counted by position, as removed posts leave gaps) are `null` when nothing is unread.
 */
export interface ForumTopic extends ForumThread {
  preview: string; lastPostNumber: number; lastPosterId: Id | null; recentRepliers: Id[]; replierCount: number;
  unread: boolean; firstUnreadNumber: number | null; firstUnreadPage: number | null;
}
/**
 * First post of a thread is the opening post (#1). `number` is fixed: a deleted post leaves a gap.
 * `authorId` is `null` once the author's account is deleted.
 */
export interface ForumPost { id: Id; threadId: Id; number: number; authorId: Id | null; body: string; markup: MessageMarkup; createdAt: IsoDateTime; editedAt: IsoDateTime | null; replyToId: Id | null; attachments?: Attachment[] }
/** What a post's header strip shows about its author: forum posts in the community, and when they joined (`null` if they left). */
export interface ForumAuthorStats { postCount: number; joinedAt: IsoDateTime | null }
/** One page of a topic. */
/** `previousNumber`: the last post before this page (`null` on the first), so a gap at its start shows. */
export interface ForumTopicPage { thread: ForumThread; posts: ForumPost[]; authors: Record<Id, ForumAuthorStats>; previousNumber: number | null; page: number; pageCount: number; total: number }
/** Where a forum post is. */
export interface ForumPostLocation { threadId: Id; channelId: Id; postNumber: number; page: number }
/** `channelId` null = a personal task; `due` a calendar day `YYYY-MM-DD`; `creatorId` null once that account is gone. */
export interface TaskItem { id: Id; channelId: Id | null; creatorId: Id | null; title: string; assigneeId: Id | null; due: string | null; priority: 'high' | 'medium' | 'low'; done: boolean }
/** Votes are secret: counts (mine included) and my own choice, never who chose what. */
export interface Poll { id: Id; channelId: Id; authorId: Id | null; question: string; options: { label: string; votes: number }[]; totalVotes: number; myVote: number | null; closesAt: IsoDateTime | null; closed: boolean }

export type NotificationKind = 'mention' | 'dm' | 'event' | 'event-invite' | 'approval' | 'announcement' | 'live' | 'document' | 'task' | 'friend-request' | 'community-invite';
export interface AppNotification {
  id: Id;
  kind: NotificationKind;
  title: string;
  body: string;
  createdAt: IsoDateTime;
  read: boolean;
  snoozedUntil: IsoDateTime | null;
  /** What it is about; `occurrence` is an event occurrence's start (not an id). */
  target: { channelId?: Id; messageId?: Id; eventId?: Id; occurrence?: string; taskId?: Id; streamId?: Id; documentId?: Id };
}

/** `isDefault`: the role every member holds; it cannot be deleted. */
export interface Role { id: Id; communityId: Id; name: string; color: string; position: number; memberCount: number; groupId: Id | null; permissions: string[]; isDefault?: boolean }
export interface MemberApplication { id: Id; communityId: Id; applicantName: string; game: string; timezone: string; submittedAt: IsoDateTime; status: 'pending' | 'approved' | 'denied'; answers: { question: string; answer: string }[] }
export interface ModerationLogEntry { id: Id; at: IsoDateTime; moderatorId: Id; action: string; target: string; reason: string }

export type FormFieldKind = 'text' | 'textarea' | 'choice';
export interface FormField { id: string; label: string; kind: FormFieldKind; required: boolean; help?: string; options?: string[]; minLength?: number }
/** Application questionnaires and general forms share one schema. */
export type FormStatus = 'submitted' | 'pending' | 'approved' | 'denied';
export interface FormDefinition { id: Id; channelId: Id; title: string; description: string; kind: 'application' | 'form'; fields: FormField[]; myResponse: Record<string, string> | null; myStatus: FormStatus | null; responseCount: number }
/** One member's answers, with the fields as they were when answered (API.md "Forms"). */
export interface FormResponse { id: Id; channelId: Id; userId: Id; fields: FormField[]; answers: Record<string, string>; status: FormStatus; reviewerId: Id | null; createdAt: IsoDateTime }
