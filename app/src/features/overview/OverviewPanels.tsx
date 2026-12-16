import { useQueryClient } from '@tanstack/react-query';
import { AtSign, Bell, CalendarDays, FileText, ListTodo, MessageSquare, Radio, UserPlus, Mail, BadgeCheck, Megaphone, Phone, Play } from 'lucide-react';
import type { AppNotification, Id, NotificationKind } from '@/types/models';
import { services } from '@/services/container';
import { qk, useLive, useNotifications, useRooms, useUsers } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { TaskListView } from '@/features/channels/ChannelViews';
import { openChannel, openModule } from '@/features/workspaces/actions';
import { openForumPost } from '@/features/forums/openPost';
import { isSnoozed, useSnoozeExpiry } from '@/lib/notifications';

/** Overview widgets: across all my communities. */

export const KIND_ICON: Record<NotificationKind, typeof Bell> = { mention: AtSign, dm: MessageSquare, event: CalendarDays, 'event-invite': CalendarDays, approval: BadgeCheck, announcement: Megaphone, live: Radio, document: FileText, task: ListTodo, 'friend-request': UserPlus, 'community-invite': Mail };

export function openTarget(n: AppNotification) {
  const { documentId, channelId } = n.target;
  if (documentId) {
    const open = (channel: Id | null) => {
      useUi.getState().set({ selectedDocument: { id: documentId, channelId: channel } });
      if (channel) openChannel(channel); else openModule('document-editor');
    };
    // Without its channel the page would open read-only: ask the server which channel it is in.
    if (channelId) open(channelId);
    else void services().documents.getDocument(documentId).then((doc) => open(doc.spaceId), () => open(null));
  } else if (n.target.channelId && n.target.messageId) {
    // A mention in a forum post opens the topic at that post; elsewhere, the channel.
    const { channelId: channel, messageId } = n.target;
    void services().communities.getChannel(channel).then(
      (c) => (c.type === 'forum' ? openForumPost(messageId, channel) : openChannel(channel)),
      () => openChannel(channel),
    );
  } else if (n.target.channelId) openChannel(n.target.channelId);
  else if (n.target.eventId) { useUi.getState().set({ selectedOccurrence: { eventId: n.target.eventId, occurrence: n.target.occurrence ?? '' } }); openModule('event-details'); }
  else if (n.target.streamId) { useSession.getState().watch(n.target.streamId); openModule('stream-player'); }
}

export function NotificationsPanel({ kinds, title = 'Notifications' }: { kinds?: NotificationKind[]; title?: string }) {
  const query = useNotifications(true);
  const qc = useQueryClient();
  const refresh = () => qc.invalidateQueries({ queryKey: qk.notifications });
  useSnoozeExpiry(query.data);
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

export const MyTasksPanel = () => <TaskListView channelId={null} />;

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
  const query = useLive();
  const watch = useSession((s) => s.watch);
  return <div className="mu-panel mu-panel-scroll"><QueryState query={query}>{(list) => <Section label="Live now">{list.map((s) => <Row key={s.id} title={s.title} sub={`${s.game} · ${s.provider}`} meta={`${s.viewerCount}`} trailing={<IconButton icon={Play} label={`Watch ${s.title}`} onClick={() => { watch(s.id); openModule('stream-player'); }} />} />)}</Section>}</QueryState></div>;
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
