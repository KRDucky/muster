import type { AppNotification, AvailabilitySlot, FormDefinition, CalendarEvent, Channel, Community, DocumentComment, DocumentContent, DocumentNode, DocumentRevision, ForumThread, GameGroup, Id, Instance, LiveStream, MemberApplication, Message, ModerationLogEntry, Poll, Role, Rsvp, TaskItem, User, VoiceRoom } from '@/types/models';
/**
 * Typed service contracts. The UI only talks to these interfaces.
 * Mock implementations live in src/mocks; REST/WebSocket implementations will replace them.
 * Every method maps 1:1 to a planned backend endpoint (see docs/INTEGRATION.md).
 */
export interface Page<T> {
    items: T[];
    nextCursor: string | null;
}
export interface IdentityService {
    me(): Promise<User>;
    getUsers(ids: Id[]): Promise<User[]>;
    setPresence(p: User['presence']): Promise<void>;
}
export interface CommunityService {
    listInstances(): Promise<Instance[]>;
    listMyCommunities(): Promise<Community[]>;
    getGroups(communityId: Id): Promise<GameGroup[]>;
    getChannels(communityId: Id): Promise<Channel[]>;
    getChannel(channelId: Id): Promise<Channel>;
    listDirectChannels(): Promise<Channel[]>;
    markRead(channelId: Id): Promise<void>;
}
export interface MessagingService {
    listMessages(channelId: Id, cursor?: string): Promise<Page<Message>>;
    send(channelId: Id, body: string, opts?: {
        replyToId?: Id;
        markup?: Message['markup'];
    }): Promise<Message>;
    edit(messageId: Id, body: string): Promise<Message>;
    remove(messageId: Id): Promise<void>;
    toggleReaction(messageId: Id, emoji: string): Promise<Message>;
    setPinned(messageId: Id, pinned: boolean): Promise<Message>;
    search(channelId: Id, query: string): Promise<Message[]>;
}
export interface VoiceDirectoryService {
    listRooms(channelId: Id): Promise<VoiceRoom[]>;
    createTemporaryRoom(channelId: Id, name: string): Promise<VoiceRoom>;
}
export interface StreamingService {
    listLive(communityId?: Id): Promise<LiveStream[]>;
    getIngest(channelId: Id, provider: LiveStream['provider']): Promise<{
        serverUrl: string;
        streamKey: string;
    }>;
}
export interface CalendarService {
    listEvents(range: {
        from: string;
        to: string;
    }, calendars?: string[]): Promise<CalendarEvent[]>;
    setRsvp(eventId: Id, rsvp: Rsvp): Promise<CalendarEvent>;
    createEvent(input: Omit<CalendarEvent, 'id' | 'goingCount' | 'maybeCount' | 'myRsvp'>): Promise<CalendarEvent>;
    getAvailability(groupId: Id, weekStart: string): Promise<AvailabilitySlot[]>;
    toggleMyAvailability(groupId: Id, day: string, hour: number): Promise<AvailabilitySlot>;
    exportIcs(eventIds: Id[]): Promise<string>;
}
export interface DocumentService {
    listTree(spaceId?: Id): Promise<DocumentNode[]>;
    getContent(docId: Id): Promise<DocumentContent>;
    save(docId: Id, markdown: string, baseRevision: number): Promise<DocumentContent>;
    publish(docId: Id): Promise<DocumentNode>;
    listRevisions(docId: Id): Promise<DocumentRevision[]>;
    restoreRevision(docId: Id, revision: number): Promise<DocumentContent>;
    listComments(docId: Id): Promise<DocumentComment[]>;
    addComment(docId: Id, anchor: string, body: string): Promise<DocumentComment>;
}
export interface CollaborationService {
    listThreads(channelId: Id): Promise<ForumThread[]>;
    listTasks(channelId: Id | null): Promise<TaskItem[]>;
    updateTask(id: Id, patch: Partial<TaskItem>): Promise<TaskItem>;
    listPolls(channelId: Id): Promise<Poll[]>;
    vote(pollId: Id, optionIndex: number | null): Promise<Poll>;
    getForm(channelId: Id): Promise<FormDefinition>;
    submitForm(formId: Id, answers: Record<string, string>): Promise<FormDefinition>;
}
export interface FederationService {
    searchDirectory(q: {
        text?: string;
        game?: string;
        language?: string;
        region?: string;
        recruitingOnly?: boolean;
    }): Promise<Community[]>;
    lookupInstance(hostOrInvite: string): Promise<Instance>;
    join(communityId: Id): Promise<void>;
    apply(communityId: Id, answers: Record<string, string>): Promise<void>;
}
export interface AdministrationService {
    listRoles(communityId: Id): Promise<Role[]>;
    saveRole(role: Role): Promise<Role>;
    reorderRoles(communityId: Id, orderedIds: Id[]): Promise<void>;
    listApplications(communityId: Id): Promise<MemberApplication[]>;
    decideApplication(id: Id, decision: 'approved' | 'denied'): Promise<MemberApplication>;
    moderationLog(communityId: Id): Promise<ModerationLogEntry[]>;
    kick(communityId: Id, userId: Id, reason: string): Promise<void>;
    ban(communityId: Id, userId: Id, reason: string): Promise<void>;
    unban(communityId: Id, userId: Id): Promise<void>;
    archiveChannel(channelId: Id, archived: boolean): Promise<void>;
    importDiscordTemplate(url: string): Promise<{
        categories: number;
        channels: number;
        roles: number;
    }>;
}
export interface NotificationService {
    list(): Promise<AppNotification[]>;
    markRead(ids: Id[], read: boolean): Promise<void>;
    snooze(id: Id, until: string): Promise<void>;
}
/** Push channel for server events (WebSocket in production). */
export type RealtimeEvent = {
    type: 'message.created';
    message: Message;
} | {
    type: 'message.updated';
    message: Message;
} | {
    type: 'presence.changed';
    userId: Id;
    presence: User['presence'];
} | {
    type: 'voice.room.updated';
    room: VoiceRoom;
} | {
    type: 'notification.created';
    notification: AppNotification;
} | {
    type: 'connection.state';
    state: ConnectionState;
};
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
    collaboration: CollaborationService;
    federation: FederationService;
    administration: AdministrationService;
    notifications: NotificationService;
    realtime: RealtimeService;
}
