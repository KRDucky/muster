import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { Id } from '@/types/models';
import { services } from '@/services/container';

/**
 * Query hooks: the only place panels get server data. Keys are centralised so
 * realtime events (see app/realtime.ts) can invalidate precisely.
 */
export const qk = {
  me: ['me'] as const,
  instances: ['instances'] as const,
  communities: ['communities'] as const,
  groups: (c: Id) => ['groups', c] as const,
  channels: (c: Id) => ['channels', c] as const,
  channel: (id: Id) => ['channel', id] as const,
  dms: ['dms'] as const,
  messages: (ch: Id) => ['messages', ch] as const,
  rooms: (ch: Id) => ['rooms', ch] as const,
  users: (ids: Id[]) => ['users', [...ids].sort().join(',')] as const,
  live: (c?: Id) => ['live', c ?? 'all'] as const,
  events: ['events'] as const,
  availability: (g: Id) => ['availability', g] as const,
  docTree: (s?: Id) => ['docTree', s ?? 'all'] as const,
  doc: (id: Id) => ['doc', id] as const,
  revisions: (id: Id) => ['revisions', id] as const,
  comments: (id: Id) => ['comments', id] as const,
  threads: (ch: Id) => ['threads', ch] as const,
  tasks: (ch: Id | null) => ['tasks', ch ?? 'mine'] as const,
  polls: (ch: Id) => ['polls', ch] as const,
  form: (ch: Id) => ['form', ch] as const,
  directory: (q: object) => ['directory', q] as const,
  roles: (c: Id) => ['roles', c] as const,
  applications: (c: Id) => ['applications', c] as const,
  modLog: (c: Id) => ['modLog', c] as const,
  notifications: ['notifications'] as const,
};

export const useMe = () => useQuery({ queryKey: qk.me, queryFn: () => services().identity.me(), staleTime: Infinity });
export const useUsers = (ids: Id[]) => useQuery({ queryKey: qk.users(ids), queryFn: () => services().identity.getUsers(ids), enabled: ids.length > 0 });
export const useInstances = () => useQuery({ queryKey: qk.instances, queryFn: () => services().communities.listInstances() });
export const useCommunities = () => useQuery({ queryKey: qk.communities, queryFn: () => services().communities.listMyCommunities() });
export const useGroups = (c: Id) => useQuery({ queryKey: qk.groups(c), queryFn: () => services().communities.getGroups(c) });
export const useChannels = (c: Id) => useQuery({ queryKey: qk.channels(c), queryFn: () => services().communities.getChannels(c) });
export const useChannel = (id: Id | undefined) => useQuery({ queryKey: qk.channel(id ?? ''), queryFn: () => services().communities.getChannel(id!), enabled: !!id });
export const useDirectChannels = () => useQuery({ queryKey: qk.dms, queryFn: () => services().communities.listDirectChannels() });
export const useMessages = (ch: Id) => useQuery({ queryKey: qk.messages(ch), queryFn: () => services().messaging.listMessages(ch) });
export const useRooms = (ch: Id) => useQuery({ queryKey: qk.rooms(ch), queryFn: () => services().voiceDirectory.listRooms(ch) });
export const useLive = (c?: Id) => useQuery({ queryKey: qk.live(c), queryFn: () => services().streaming.listLive(c) });
export const useEvents = () => useQuery({ queryKey: qk.events, queryFn: () => services().calendar.listEvents({ from: '2026-11-30', to: '2027-01-31' }) });
export const useAvailability = (g: Id) => useQuery({ queryKey: qk.availability(g), queryFn: () => services().calendar.getAvailability(g, 'week') });
export const useDocTree = (space?: Id) => useQuery({ queryKey: qk.docTree(space), queryFn: () => services().documents.listTree(space) });
export const useDocContent = (id: Id) => useQuery({ queryKey: qk.doc(id), queryFn: () => services().documents.getContent(id) });
export const useRevisions = (id: Id) => useQuery({ queryKey: qk.revisions(id), queryFn: () => services().documents.listRevisions(id) });
export const useDocComments = (id: Id) => useQuery({ queryKey: qk.comments(id), queryFn: () => services().documents.listComments(id) });
export const useThreads = (ch: Id) => useQuery({ queryKey: qk.threads(ch), queryFn: () => services().collaboration.listThreads(ch) });
export const useTasks = (ch: Id | null) => useQuery({ queryKey: qk.tasks(ch), queryFn: () => services().collaboration.listTasks(ch) });
export const usePolls = (ch: Id) => useQuery({ queryKey: qk.polls(ch), queryFn: () => services().collaboration.listPolls(ch) });
export const useForm = (ch: Id) => useQuery({ queryKey: qk.form(ch), queryFn: () => services().collaboration.getForm(ch) });
export const useNotifications = () => useQuery({ queryKey: qk.notifications, queryFn: () => services().notifications.list() });
export const useRoles = (c: Id) => useQuery({ queryKey: qk.roles(c), queryFn: () => services().administration.listRoles(c) });
export const useApplications = (c: Id) => useQuery({ queryKey: qk.applications(c), queryFn: () => services().administration.listApplications(c) });
export const useModLog = (c: Id) => useQuery({ queryKey: qk.modLog(c), queryFn: () => services().administration.moderationLog(c) });

/** Mutation that invalidates the given keys on success. */
export function useInvalidatingMutation<A, R>(fn: (a: A) => Promise<R>, keys: readonly (readonly unknown[])[]) {
  const qc = useQueryClient();
  return useMutation({ mutationFn: fn, onSuccess: () => keys.forEach((k) => qc.invalidateQueries({ queryKey: k })) });
}
