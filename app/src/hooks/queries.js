import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { services } from '@/services/container';
/**
 * Query hooks: the only place panels get server data. Keys are centralised so
 * realtime events (see app/realtime.ts) can invalidate precisely.
 */
export const qk = {
    me: ['me'],
    instances: ['instances'],
    communities: ['communities'],
    groups: (c) => ['groups', c],
    channels: (c) => ['channels', c],
    channel: (id) => ['channel', id],
    dms: ['dms'],
    messages: (ch) => ['messages', ch],
    rooms: (ch) => ['rooms', ch],
    users: (ids) => ['users', [...ids].sort().join(',')],
    live: (c) => ['live', c ?? 'all'],
    events: ['events'],
    availability: (g) => ['availability', g],
    docTree: (s) => ['docTree', s ?? 'all'],
    doc: (id) => ['doc', id],
    revisions: (id) => ['revisions', id],
    comments: (id) => ['comments', id],
    threads: (ch) => ['threads', ch],
    tasks: (ch) => ['tasks', ch ?? 'mine'],
    polls: (ch) => ['polls', ch],
    form: (ch) => ['form', ch],
    directory: (q) => ['directory', q],
    roles: (c) => ['roles', c],
    applications: (c) => ['applications', c],
    modLog: (c) => ['modLog', c],
    notifications: ['notifications'],
};
export const useMe = () => useQuery({ queryKey: qk.me, queryFn: () => services().identity.me(), staleTime: Infinity });
export const useUsers = (ids) => useQuery({ queryKey: qk.users(ids), queryFn: () => services().identity.getUsers(ids), enabled: ids.length > 0 });
export const useInstances = () => useQuery({ queryKey: qk.instances, queryFn: () => services().communities.listInstances() });
export const useCommunities = () => useQuery({ queryKey: qk.communities, queryFn: () => services().communities.listMyCommunities() });
export const useGroups = (c) => useQuery({ queryKey: qk.groups(c), queryFn: () => services().communities.getGroups(c) });
export const useChannels = (c) => useQuery({ queryKey: qk.channels(c), queryFn: () => services().communities.getChannels(c) });
export const useChannel = (id) => useQuery({ queryKey: qk.channel(id ?? ''), queryFn: () => services().communities.getChannel(id), enabled: !!id });
export const useDirectChannels = () => useQuery({ queryKey: qk.dms, queryFn: () => services().communities.listDirectChannels() });
export const useMessages = (ch) => useQuery({ queryKey: qk.messages(ch), queryFn: () => services().messaging.listMessages(ch) });
export const useRooms = (ch) => useQuery({ queryKey: qk.rooms(ch), queryFn: () => services().voiceDirectory.listRooms(ch) });
export const useLive = (c) => useQuery({ queryKey: qk.live(c), queryFn: () => services().streaming.listLive(c) });
export const useEvents = () => useQuery({ queryKey: qk.events, queryFn: () => services().calendar.listEvents({ from: '2026-11-30', to: '2027-01-31' }) });
export const useAvailability = (g) => useQuery({ queryKey: qk.availability(g), queryFn: () => services().calendar.getAvailability(g, 'week') });
export const useDocTree = (space) => useQuery({ queryKey: qk.docTree(space), queryFn: () => services().documents.listTree(space) });
export const useDocContent = (id) => useQuery({ queryKey: qk.doc(id), queryFn: () => services().documents.getContent(id) });
export const useRevisions = (id) => useQuery({ queryKey: qk.revisions(id), queryFn: () => services().documents.listRevisions(id) });
export const useDocComments = (id) => useQuery({ queryKey: qk.comments(id), queryFn: () => services().documents.listComments(id) });
export const useThreads = (ch) => useQuery({ queryKey: qk.threads(ch), queryFn: () => services().collaboration.listThreads(ch) });
export const useTasks = (ch) => useQuery({ queryKey: qk.tasks(ch), queryFn: () => services().collaboration.listTasks(ch) });
export const usePolls = (ch) => useQuery({ queryKey: qk.polls(ch), queryFn: () => services().collaboration.listPolls(ch) });
export const useForm = (ch) => useQuery({ queryKey: qk.form(ch), queryFn: () => services().collaboration.getForm(ch) });
export const useNotifications = () => useQuery({ queryKey: qk.notifications, queryFn: () => services().notifications.list() });
export const useRoles = (c) => useQuery({ queryKey: qk.roles(c), queryFn: () => services().administration.listRoles(c) });
export const useApplications = (c) => useQuery({ queryKey: qk.applications(c), queryFn: () => services().administration.listApplications(c) });
export const useModLog = (c) => useQuery({ queryKey: qk.modLog(c), queryFn: () => services().administration.moderationLog(c) });
/** Mutation that invalidates the given keys on success. */
export function useInvalidatingMutation(fn, keys) {
    const qc = useQueryClient();
    return useMutation({ mutationFn: fn, onSuccess: () => keys.forEach((k) => qc.invalidateQueries({ queryKey: k })) });
}
