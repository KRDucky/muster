import { useMemo } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { AtSign, Bell, CalendarDays, FileText, ListTodo, MessageSquare, Radio, UserPlus, Mail, BadgeCheck, Megaphone, Phone, Play } from 'lucide-react';
import type { AppNotification, NotificationKind } from '@/types/models';
import { services } from '@/services/container';
import { qk, useChannels, useCommunities, useDirectChannels, useEvents, useLive, useNotifications, useRooms, useUsers } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { TaskListView } from '@/features/channels/ChannelViews';
import { openChannel, openModule } from '@/features/workspaces/actions';
import { isSnoozed } from '@/lib/notifications';
import { selectOccurrence } from '@/features/calendar/CalendarPanels';

/** Overview widgets. Each respects the Overview scope (all communities or one). */
const inScope = (communityId: string | null) => { const s = useUi.getState().overviewScope; return s === 'all' || communityId === null || communityId === s; };
const useScope = () => useUi((s) => s.overviewScope);

export const KIND_ICON: Record<NotificationKind, typeof Bell> = { mention: AtSign, dm: MessageSquare, event: CalendarDays, 'event-invite': CalendarDays, approval: BadgeCheck, announcement: Megaphone, live: Radio, document: FileText, task: ListTodo, 'friend-request': UserPlus, 'community-invite': Mail };

export function openTarget(n: AppNotification) {
  if (n.target.documentId) {
    useUi.getState().set({ selectedDocument: { id: n.target.documentId, channelId: n.target.channelId ?? null } });
    if (n.target.channelId) openChannel(n.target.channelId); else openModule('document-editor');
  } else if (n.target.channelId) openChannel(n.target.channelId);
  else if (n.target.eventId) { useUi.getState().set({ selectedOccurrence: { eventId: n.target.eventId, occurrence: '' } }); openModule('event-details'); }
  else if (n.target.streamId) { useSession.getState().watch(n.target.streamId); openModule('stream-player'); }
}

export function NotificationsPanel({ kinds, title = 'Notifications' }: { kinds?: NotificationKind[]; title?: string }) {
  const query = useNotifications();
  const qc = useQueryClient();
  const refresh = () => qc.invalidateQueries({ queryKey: qk.notifications });
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={query} isEmpty={(l) => !l.filter((n) => (!kinds || kinds.includes(n.kind)) && !isSnoozed(n)).length} empty={{ title: 'All caught up', body: 'New activity across your communities lands here.' }}>
        {(list) => {
          const items = list.filter((n) => (!kinds || kinds.includes(n.kind)) && !isSnoozed(n));
          const byKind = [...new Set(items.map((n) => n.kind))];
          return <>{byKind.map((k) => <Section key={k} label={title === 'Notifications' ? k : title}>{items.filter((n) => n.kind === k).map((n) => { const Icon = KIND_ICON[n.kind]; return (
            <Row key={n.id} onClick={() => { void services().notifications.markRead([n.id], true).then(refresh); openTarget(n); }} selected={!n.read} leading={<Icon size={18} aria-hidden color={n.read ? 'var(--mu-text-3)' : 'var(--mu-accent)'} />} title={n.title} sub={n.body} meta={new Date(n.createdAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}
              trailing={<IconButton icon={Bell} label="Snooze for 1 hour" onClick={() => void services().notifications.snooze(n.id, new Date(Date.now() + 36e5).toISOString()).then(refresh)} />} />
          ); })}</Section>)}</>;
        }}
      </QueryState>
    </div>
  );
}

export const ActivityPanel = () => <NotificationsPanel title="Recent activity" kinds={['document', 'announcement', 'live', 'approval']} />;
export const InvitationsPanel = () => <NotificationsPanel title="Invitations" kinds={['community-invite', 'event-invite', 'friend-request']} />;
export const AnnouncementsWidget = () => <NotificationsPanel title="Important" kinds={['announcement']} />;
export const MyTasksPanel = () => <TaskListView channelId={null} />;

export function UnreadPanel() {
  useScope();
  const dms = useDirectChannels();
  const communities = useCommunities().data ?? [];
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={dms}>{(list) => <Section label="Direct">{list.filter((c) => c.unreadCount).map((c) => <Row key={c.id} title={c.name} trailing={<span className="mu-badge">{c.unreadCount}</span>} onClick={() => openChannel(c.id)} />)}</Section>}</QueryState>
      {communities.filter((c) => inScope(c.id)).map((c) => <UnreadForCommunity key={c.id} communityId={c.id} name={c.name} />)}
    </div>
  );
}
function UnreadForCommunity({ communityId, name }: { communityId: string; name: string }) {
  const channels = useChannels(communityId).data;
  const list = (channels ?? []).filter((c) => c.unreadCount > 0);
  if (!list.length) return null;
  return <Section label={name}>{list.map((c) => <Row key={c.id} title={`#${c.name}`} onClick={() => openChannel(c.id)} trailing={<span className="mu-badge" data-tone={c.mentionCount ? 'accent' : undefined}>{c.mentionCount ? '@' : c.unreadCount}</span>} />)}</Section>;
}

const UPCOMING_DAYS = 14;
/** The next two weeks of occurrences in the communities shown (and my personal events). */
export function UpcomingEventsPanel() {
  useScope();
  const range = useMemo(() => { const now = new Date(); now.setMinutes(0, 0, 0); return { from: now.toISOString(), to: new Date(now.getTime() + UPCOMING_DAYS * 864e5).toISOString() }; }, []);
  const query = useEvents(range);
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={query} isEmpty={(evs) => !evs.length} empty={{ title: 'Nothing coming up', body: 'Events in the next two weeks appear here.' }}>{(evs) => <Section label="Next 2 weeks">{evs.filter((e) => e.communityId === null || inScope(e.communityId)).map((e) => (
        <Row key={`${e.id}@${e.occurrenceStart}`} onClick={() => selectOccurrence(e)} leading={<CalendarDays size={18} aria-hidden />} title={e.title} sub={`${new Date(e.occurrenceStart).toLocaleString([], { weekday: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })}${e.communityId ? '' : ' · Personal'}`}
          meta={e.participantLimit !== null ? `${e.goingCount}/${e.participantLimit}` : `${e.goingCount} going`} trailing={e.myRsvp ? <span className="mu-tag" style={{ color: e.myRsvp === 'going' ? 'var(--mu-ok)' : 'var(--mu-warn)' }}>{e.myRsvp}</span> : null} />
      ))}</Section>}</QueryState>
    </div>
  );
}

export function ActiveVoicePanel() {
  const voiceChannels = ['fleet-comms', 'dive-squad', 'lounge', 'blk-voice'];
  return <div className="mu-panel mu-panel-scroll">{voiceChannels.map((id) => <ActiveRooms key={id} channelId={id} />)}</div>;
}
function ActiveRooms({ channelId }: { channelId: string }) {
  const rooms = useRooms(channelId).data ?? [];
  const s = useSession();
  return <>{rooms.filter((r) => r.participantIds.length).map((r) => (
    <Row key={r.id} title={r.name} sub={channelId} leading={<RoomAvatars ids={r.participantIds} />}
      trailing={s.voice?.roomId === r.id ? <Button variant="danger" onClick={() => void s.leaveVoice()}>Leave</Button> : <Button variant="primary" onClick={() => void s.joinRoom(channelId, r.id)}>Join</Button>} />
  ))}</>;
}
function RoomAvatars({ ids }: { ids: string[] }) {
  const users = useUsers(ids).data ?? [];
  const speaking = useSession((s) => s.speaking);
  return <span style={{ display: 'flex' }}>{users.slice(0, 4).map((u) => <Avatar key={u.id} name={u.displayName} size={20} speaking={!!speaking[u.id]} />)}</span>;
}

export function LiveNowPanel() {
  useScope();
  const query = useLive();
  const watch = useSession((s) => s.watch);
  return <div className="mu-panel mu-panel-scroll"><QueryState query={query}>{(list) => <Section label="Live now">{list.filter((s) => inScope(s.communityId)).map((s) => <Row key={s.id} title={s.title} sub={`${s.game} · ${s.provider}`} meta={`${s.viewerCount}`} trailing={<IconButton icon={Play} label={`Watch ${s.title}`} onClick={() => { watch(s.id); openModule('stream-player'); }} />} />)}</Section>}</QueryState></div>;
}

export function FriendsPanel() {
  const users = useUsers(['rook', 'vesper', 'mako', 'wren', 'pike', 'halcyon', 'nyx', 'juno']);
  const startCall = useSession((s) => s.startCall);
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={users}>{(list) => <Section label={`Online · ${list.filter((u) => u.presence !== 'offline').length}`}>{list.map((u) => (
        <Row key={u.id} leading={<Avatar name={u.displayName} presence={u.presence} />} title={u.displayName} sub={u.activity ?? u.presence}
          trailing={<><IconButton icon={MessageSquare} label={`Message ${u.displayName}`} onClick={() => openModule('direct-messages')} /><IconButton icon={Phone} label={`Call ${u.displayName}`} onClick={() => { void startCall(u.displayName, [u.id], false); openModule('call'); }} /></>} />
      ))}</Section>}</QueryState>
    </div>
  );
}

export { MembersPanel } from '@/features/messaging/MembersPanel';
