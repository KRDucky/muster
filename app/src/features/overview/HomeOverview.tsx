import { useMemo } from 'react';
import { useQueries } from '@tanstack/react-query';
import { CalendarDays, ListTodo } from 'lucide-react';
import type { AppNotification, NotificationKind } from '@/types/models';
import { services } from '@/services/container';
import { qk, useCommunities, useDirectChannels, useEvents, useNotifications, useTasks } from '@/hooks/queries';
import { Row, Section } from '@/components/ui/primitives';
import { StateMessage } from '@/components/ui/QueryState';
import { openChannel, openModule } from '@/features/workspaces/actions';
import { selectOccurrence } from '@/features/calendar/CalendarPanels';
import { isSnoozed } from '@/lib/notifications';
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
  const range = useMemo(() => { const now = new Date(); now.setMinutes(0, 0, 0); return { from: now.toISOString(), to: new Date(now.getTime() + UPCOMING_DAYS * 864e5).toISOString() }; }, []);
  const dms = useDirectChannels();
  const communities = useCommunities().data ?? [];
  const channelLists = useQueries({ queries: communities.map((c) => ({ queryKey: qk.channels(c.id), queryFn: () => services().communities.getChannels(c.id) })) });
  const events = useEvents(range);
  const notes = useNotifications();
  const tasks = useTasks(null);

  const unreadDms = (dms.data ?? []).filter((c) => c.unreadCount > 0);
  const unreadChannels = channelLists.flatMap((q) => (q.data ?? []).filter((c) => c.unreadCount > 0 && !c.archived));
  const upcoming = events.data ?? [];
  const fresh = (notes.data ?? []).filter((n) => !n.read && !isSnoozed(n));
  const byKind = KINDS.map(([label, kinds]) => [label, fresh.filter((n) => kinds.includes(n.kind))] as const);
  const open = (tasks.data ?? []).filter((t) => !t.done);
  const settled = [dms, events, notes, tasks, ...channelLists].every((q) => !q.isPending);
  const any = unreadDms.length + unreadChannels.length + upcoming.length + fresh.length + open.length > 0;

  const note = (n: AppNotification) => { const Icon = KIND_ICON[n.kind]; return <Row key={n.id} onClick={() => { void services().notifications.markRead([n.id], true); openTarget(n); }} leading={<Icon size={18} aria-hidden />} title={n.title} sub={n.body} />; };
  return (
    <div className="mu-panel mu-panel-scroll">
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
      {byKind.map(([label, list]) => list.length > 0 && <Section key={label} label={label}>{list.slice(0, ROWS).map(note)}</Section>)}
      {open.length > 0 && (
        <Section label="My tasks">{open.slice(0, ROWS).map((t) => <Row key={t.id} onClick={() => openModule('my-tasks')} leading={<ListTodo size={18} aria-hidden />} title={t.title} sub={t.due ?? undefined} />)}</Section>
      )}
      {settled && !any && <StateMessage title="All caught up" body="Unread messages, events, invitations and tasks show up here." />}
    </div>
  );
}
