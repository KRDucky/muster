import { useQueries, useQueryClient } from '@tanstack/react-query';
import { CalendarDays, ListTodo, Radio } from 'lucide-react';
import type { AppNotification, NotificationKind } from '@/types/models';
import { services } from '@/services/container';
import { useHourWindow } from '@/hooks/useTimeWindow';
import { qk, useCommunities, useDirectChannels, useEvents, useLive, useNotifications, useTasks } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { Button, Row, Section } from '@/components/ui/primitives';
import { LeftOutNotice } from '@/components/ui/LeftOutNotice';
import { StateMessage } from '@/components/ui/QueryState';
import { openChannel, openModule } from '@/features/workspaces/actions';
import { selectOccurrence } from '@/features/calendar/CalendarPanels';
import { isSnoozed, useSnoozeExpiry } from '@/lib/notifications';
import { KIND_ICON, openTarget } from './OverviewPanels';

const UPCOMING_DAYS = 14;
const ROWS = 5;
/** Notification kinds per section; announcements are not repeated under Activity. */
const KINDS: [string, NotificationKind[]][] = [
  ['Invitations', ['community-invite', 'event-invite', 'friend-request']],
  ['Announcements', ['announcement']],
  ['Activity', ['document', 'live', 'approval']],
];

/**
 * Home's overview, as Guilded's: what needs me, in one column. A section shows only when it has
 * something; a section whose source fails is left out rather than shown as an error.
 */
export function HomeOverviewPanel() {
  const range = useHourWindow(UPCOMING_DAYS);
  const dms = useDirectChannels();
  const qc = useQueryClient();
  const communityList = useCommunities();
  const communities = communityList.data ?? [];
  const channelLists = useQueries({ queries: communities.map((c) => ({ queryKey: qk.channels(c.id), queryFn: () => services().communities.getChannels(c.id) })) });
  const events = useEvents(range);
  const notes = useNotifications();
  useSnoozeExpiry(notes.data);
  const tasks = useTasks(null);
  // Best effort: a server that can't list streams leaves the section out (not a failure of the overview).
  const live = useLive().data ?? [];

  const unreadDms = (dms.data ?? []).filter((c) => c.unreadCount > 0);
  const unreadChannels = channelLists.flatMap((q) => (q.data ?? []).filter((c) => c.unreadCount > 0 && !c.archived));
  const upcoming = events.data ?? [];
  const fresh = (notes.data ?? []).filter((n) => !n.read && !isSnoozed(n));
  const byKind = KINDS.map(([label, kinds]) => [label, fresh.filter((n) => kinds.includes(n.kind))] as const);
  const open = (tasks.data ?? []).filter((t) => !t.done);
  const sources = [communityList, dms, events, notes, tasks, ...channelLists];
  const settled = sources.every((q) => !q.isPending);
  // A source that failed may hold what needs me: never call that "caught up".
  const failed = sources.some((q) => q.isError);
  const retry = () => sources.filter((q) => q.isError).forEach((q) => void q.refetch());
  // Only kinds a section lists count: the rest (mentions, events, tasks) are in the bell and the sections above.
  const listed = byKind.reduce((n, [, list]) => n + list.length, 0);
  const any = unreadDms.length + unreadChannels.length + upcoming.length + live.length + listed + open.length > 0;

  const note = (n: AppNotification) => { const Icon = KIND_ICON[n.kind]; return <Row key={n.id} onClick={() => { void services().notifications.markRead([n.id], true).catch(() => undefined).then(() => qc.invalidateQueries({ queryKey: qk.notifications })); openTarget(n); }} leading={<Icon size={18} aria-hidden />} title={n.title} sub={n.body} />; };
  return (
    <div className="mu-panel mu-panel-scroll">
      <LeftOutNotice list="events" queryKey={qk.events} />
      {unreadDms.length + unreadChannels.length > 0 && (
        <Section label="Unread">
          {unreadDms.map((c) => <Row key={c.id} title={c.name} trailing={<span className="mu-badge">{c.unreadCount}</span>} onClick={() => openChannel(c.id)} />)}
          {unreadChannels.map((c) => <Row key={c.id} title={`#${c.name}`} trailing={<span className="mu-badge" data-tone={c.mentionCount ? 'accent' : undefined}>{c.mentionCount ? '@' : c.unreadCount}</span>} onClick={() => openChannel(c.id)} />)}
        </Section>
      )}
      {upcoming.length > 0 && (
        <Section label="Upcoming">{upcoming.slice(0, ROWS).map((e) => (
          <Row key={`${e.id}@${e.occurrenceStart}`} onClick={() => selectOccurrence(e)} leading={<CalendarDays size={18} aria-hidden />} title={e.title}
            sub={new Date(e.occurrenceStart).toLocaleString([], { weekday: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })} />
        ))}</Section>
      )}
      {live.length > 0 && (
        <Section label="Live now">{live.slice(0, ROWS).map((st) => (
          <Row key={st.id} onClick={() => { useSession.getState().watch(st.id); openModule('stream-player'); }} leading={<Radio size={18} aria-hidden color="var(--mu-live)" />} title={st.title} sub={st.game} meta={`${st.viewerCount}`} />
        ))}</Section>
      )}
      {byKind.map(([label, list]) => list.length > 0 && <Section key={label} label={label}>{list.slice(0, ROWS).map(note)}</Section>)}
      {open.length > 0 && (
        <Section label="My tasks">{open.slice(0, ROWS).map((t) => <Row key={t.id} onClick={() => openModule('my-tasks')} leading={<ListTodo size={18} aria-hidden />} title={t.title} sub={t.due ?? undefined} />)}</Section>
      )}
      {settled && failed && <StateMessage title="Some of your overview couldn't load" body="What's shown may be missing items." action={<Button onClick={retry}>Retry</Button>} />}
      {settled && !failed && !any && <StateMessage title="All caught up" body="Unread messages, events, invitations and tasks show up here." />}
    </div>
  );
}
