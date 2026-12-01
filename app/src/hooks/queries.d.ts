import type { Id } from '@/types/models';
/**
 * Query hooks: the only place panels get server data. Keys are centralised so
 * realtime events (see app/realtime.ts) can invalidate precisely.
 */
export declare const qk: {
    me: readonly ['me'];
    instances: readonly ['instances'];
    communities: readonly ['communities'];
    groups: (c: Id) => readonly ['groups', string];
    channels: (c: Id) => readonly ['channels', string];
    channel: (id: Id) => readonly ['channel', string];
    dms: readonly ['dms'];
    messages: (ch: Id) => readonly ['messages', string];
    rooms: (ch: Id) => readonly ['rooms', string];
    users: (ids: Id[]) => readonly ['users', string];
    live: (c?: Id) => readonly ['live', string];
    events: readonly ['events'];
    availability: (g: Id) => readonly ['availability', string];
    docTree: (s?: Id) => readonly ['docTree', string];
    doc: (id: Id) => readonly ['doc', string];
    revisions: (id: Id) => readonly ['revisions', string];
    comments: (id: Id) => readonly ['comments', string];
    threads: (ch: Id) => readonly ['threads', string];
    tasks: (ch: Id | null) => readonly ['tasks', string];
    polls: (ch: Id) => readonly ['polls', string];
    form: (ch: Id) => readonly ['form', string];
    directory: (q: object) => readonly ['directory', object];
    roles: (c: Id) => readonly ['roles', string];
    applications: (c: Id) => readonly ['applications', string];
    modLog: (c: Id) => readonly ['modLog', string];
    notifications: readonly ['notifications'];
};
export declare const useMe: () => import("@tanstack/react-query").UseQueryResult<import("@/types/models").User, Error>;
export declare const useUsers: (ids: Id[]) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").User[], Error>;
export declare const useInstances: () => import("@tanstack/react-query").UseQueryResult<import("@/types/models").Instance[], Error>;
export declare const useCommunities: () => import("@tanstack/react-query").UseQueryResult<import("@/types/models").Community[], Error>;
export declare const useGroups: (c: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").GameGroup[], Error>;
export declare const useChannels: (c: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").Channel[], Error>;
export declare const useChannel: (id: Id | undefined) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").Channel, Error>;
export declare const useDirectChannels: () => import("@tanstack/react-query").UseQueryResult<import("@/types/models").Channel[], Error>;
export declare const useMessages: (ch: Id) => import("@tanstack/react-query").UseQueryResult<import("../services/types").Page<import("@/types/models").Message>, Error>;
export declare const useRooms: (ch: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").VoiceRoom[], Error>;
export declare const useLive: (c?: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").LiveStream[], Error>;
export declare const useEvents: () => import("@tanstack/react-query").UseQueryResult<import("@/types/models").CalendarEvent[], Error>;
export declare const useAvailability: (g: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").AvailabilitySlot[], Error>;
export declare const useDocTree: (space?: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").DocumentNode[], Error>;
export declare const useDocContent: (id: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").DocumentContent, Error>;
export declare const useRevisions: (id: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").DocumentRevision[], Error>;
export declare const useDocComments: (id: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").DocumentComment[], Error>;
export declare const useThreads: (ch: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").ForumThread[], Error>;
export declare const useTasks: (ch: Id | null) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").TaskItem[], Error>;
export declare const usePolls: (ch: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").Poll[], Error>;
export declare const useForm: (ch: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").FormDefinition, Error>;
export declare const useNotifications: () => import("@tanstack/react-query").UseQueryResult<import("@/types/models").AppNotification[], Error>;
export declare const useRoles: (c: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").Role[], Error>;
export declare const useApplications: (c: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").MemberApplication[], Error>;
export declare const useModLog: (c: Id) => import("@tanstack/react-query").UseQueryResult<import("@/types/models").ModerationLogEntry[], Error>;
/** Mutation that invalidates the given keys on success. */
export declare function useInvalidatingMutation<A, R>(fn: (a: A) => Promise<R>, keys: readonly (readonly unknown[])[]): import("@tanstack/react-query").UseMutationResult<R, Error, A, unknown>;
