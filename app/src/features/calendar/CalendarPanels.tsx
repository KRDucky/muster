import { Fragment, useMemo, useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import type { IDockviewPanelProps } from 'dockview-react';
import { ChevronLeft, ChevronRight, Download, Pencil, Plus, Sparkles } from 'lucide-react';
import type { CalendarEvent, Channel, RsvpChoice } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { services } from '@/services/container';
import { originOf } from '@/services/http/scopedId';
import { downloadText } from '@/lib/download';
import { problemOf } from '@/lib/problem';
import { qk, useAvailability, useCommunities, useEvents, useMeFor, useUsers } from '@/hooks/queries';
import { canManageStructure } from '@/features/communities/StructureDialogs';
import { useUi } from '@/stores/uiStore';
import { openModule } from '@/features/workspaces/actions';
import { Button, Chip, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { LeftOutNotice } from '@/components/ui/LeftOutNotice';
import { AGENDA_DAYS, COMMON_ZONES, dayOffsets, fromZonedInput, monthGrid, myTimeZone, occurrencesOn, rangeDays, rangeFor } from './dates';
import { calendarColor, useChannelsOfType } from './calendars';
import { EventEditorDialog } from './EventEditorDialog';

type View = NonNullable<ModuleParams['calendarView']>;
/** The most events one export request may name (API.md "Calendar"). */
const EXPORT_MAX = 100;
const keyOf = (e: CalendarEvent) => e.channelId ?? 'personal';
const occKey = (e: CalendarEvent) => `${e.id}@${e.occurrenceStart}`;
export const fmtTime = (iso: string, tz: string) => new Date(iso).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', ...(tz === 'local' ? {} : { timeZone: tz }) });
const zones = () => [...new Set(['local', myTimeZone(), ...COMMON_ZONES])];

/** Shows an occurrence in the event details panel. */
export function selectOccurrence(e: Pick<CalendarEvent, 'id' | 'occurrenceStart'>) {
  useUi.getState().set({ selectedOccurrence: { eventId: e.id, occurrence: e.occurrenceStart } });
  openModule('event-details');
}

/** Month / week / day / agenda over the occurrences in view: one calendar channel's, or every calendar I can see. */
export function CalendarPanel({ params, api, channel }: IDockviewPanelProps<ModuleParams> & { channel?: Channel }) {
  // A calendar channel's body passes the channel; the calendar card on Events is pointed at one by params.
  const scope = channel?.id ?? params.channelId;
  const [view, setView] = useState<View>(params.calendarView ?? 'month');
  const [cursor, setCursor] = useState(() => new Date());
  const [tz, setTz] = useState<string>('local');
  const [hidden, setHidden] = useState<Set<string>>(new Set());
  const [creating, setCreating] = useState<{ start: Date; zone: string } | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const range = useMemo(() => rangeFor(view, cursor), [view, cursor]);
  const query = useEvents(range, scope);
  const calendars = useChannelsOfType('calendar');
  const changeView = (v: View) => { setView(v); api.updateParameters({ calendarView: v }); };
  const step = (dir: number) => { const d = new Date(cursor); if (view === 'month') { d.setDate(1); d.setMonth(d.getMonth() + dir); } else d.setDate(d.getDate() + dir * (view === 'day' ? 1 : view === 'agenda' ? AGENDA_DAYS : 7)); setCursor(d); };
  const chips = scope ? [] : [...calendars.map((c) => ({ key: c.channel.id, label: `${c.channel.name} · ${c.community.name}` })), { key: 'personal', label: 'Personal' }];
  const visible = (query.data ?? []).filter((e) => !hidden.has(keyOf(e)));
  /** One iCalendar file per server: an export names events on one server only, at most 100 of them. */
  const exportVisible = async () => {
    const byServer = new Map<string, string[]>();
    for (const e of visible) { const o = originOf(e.id) ?? ''; if (!byServer.has(o)) byServer.set(o, []); if (!byServer.get(o)!.includes(e.id)) byServer.get(o)!.push(e.id); }
    const capped: string[] = [];
    try {
      for (const [origin, ids] of byServer) {
        // Mock data has ids without a server.
        const host = origin ? new URL(origin).host : null;
        downloadText(`muster-${host ?? 'events'}.ics`, await services().calendar.exportIcs(ids.slice(0, EXPORT_MAX)), 'text/calendar');
        if (ids.length > EXPORT_MAX) capped.push(`Exported the first ${EXPORT_MAX} of ${ids.length} events from ${host ?? 'this calendar'}; step to a shorter view for the rest.`);
      }
      setProblem(byServer.size ? capped.join(' ') || null : 'No events in view to export.');
    } catch (e) { setProblem(problemOf(e)); }
  };
  return (
    <div className="mu-panel">
      <div role="toolbar" aria-label="Calendar" style={{ display: 'flex', flexWrap: 'wrap', gap: 6, alignItems: 'center', padding: '8px 10px', borderBottom: '1px solid var(--mu-line)' }}>
        <IconButton icon={ChevronLeft} label="Previous" onClick={() => step(-1)} />
        <Button onClick={() => setCursor(new Date())}>Today</Button>
        {/* The calendar card pointed at one calendar (Events): the way back to every calendar. */}
        {!channel && params.channelId && <Button variant="ghost" onClick={() => api.updateParameters({ channelId: undefined })}>All calendars</Button>}
        <IconButton icon={ChevronRight} label="Next" onClick={() => step(1)} />
        <strong style={{ margin: '0 6px' }}>{view === 'day' ? cursor.toLocaleDateString([], { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' }) : view === 'week' ? `Week of ${rangeDays(cursor, 'week')[0]!.toLocaleDateString([], { month: 'short', day: 'numeric', year: 'numeric' })}` : cursor.toLocaleDateString([], { month: 'long', year: 'numeric' })}</strong>
        <span style={{ flex: 1 }} />
        <Segmented label="View" value={view} onChange={changeView} options={[{ value: 'month', label: 'Month' }, { value: 'week', label: 'Week' }, { value: 'day', label: 'Day' }, { value: 'agenda', label: 'Agenda' }]} />
        <select className="mu-input" aria-label="Time zone" value={tz} onChange={(e) => setTz(e.target.value)}>{zones().map((z) => <option key={z} value={z}>{z === 'local' ? 'Local time' : z}</option>)}</select>
        <Button icon={Plus} onClick={() => setCreating({ start: cursor, zone: tz === 'local' ? myTimeZone() : tz })}>New event</Button>
        <IconButton icon={Download} label="Export iCalendar (.ics)" onClick={() => void exportVisible()} />
      </div>
      {chips.length > 1 && (
        <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }}>
          {chips.map((c) => <Chip key={c.key} pressed={!hidden.has(c.key)} onClick={() => { const n = new Set(hidden); if (n.has(c.key)) n.delete(c.key); else n.add(c.key); setHidden(n); }}><span style={{ display: 'inline-block', width: 8, height: 8, borderRadius: 2, background: calendarColor(c.key), marginRight: 5 }} />{c.label}</Chip>)}
        </div>
      )}
      {!scope && <LeftOutNotice list="events" queryKey={qk.events} />}
      {problem && <p role="alert" className="mu-error-text" style={{ margin: '6px 10px' }}>{problem}</p>}
      <QueryState query={query}>
        {() => {
          if (view === 'agenda') return <Agenda events={visible} from={cursor} tz={tz} />;
          if (view === 'month') return <Month events={visible} cursor={cursor} tz={tz} />;
          return <TimeGrid events={visible} days={rangeDays(cursor, view)} tz={tz} onCreate={setCreating} />;
        }}
      </QueryState>
      <EventEditorDialog open={creating !== null} onOpenChange={(o) => { if (!o) setCreating(null); }} defaultStart={creating?.start} defaultTimeZone={creating?.zone} defaultChannelId={scope} />
    </div>
  );
}

function Month({ events, cursor, tz }: { events: CalendarEvent[]; cursor: Date; tz: string }) {
  const days = useMemo(() => monthGrid(cursor), [cursor]);
  return (
    <section aria-label="Month" style={{ flex: 1, minHeight: 0, display: 'grid', gridTemplateColumns: 'repeat(7, minmax(0, 1fr))', gridTemplateRows: `repeat(${days.length / 7}, minmax(0, 1fr))` }}>
      {days.map(({ date, inMonth }) => {
        const evs = occurrencesOn(events, date, tz);
        return (
          <div key={date.toISOString()} aria-label={date.toDateString()} style={{ borderRight: '1px solid var(--mu-line)', borderBottom: '1px solid var(--mu-line)', padding: 4, minHeight: 0, overflow: 'hidden', background: inMonth ? undefined : 'var(--mu-bg-0)' }}>
            <span className="mu-mono" style={{ fontSize: 11.5, color: inMonth ? 'var(--mu-text)' : 'var(--mu-text-3)' }}>{date.getDate()}</span>
            {evs.slice(0, 3).map((e) => <button key={occKey(e)} type="button" onClick={() => selectOccurrence(e)} style={{ display: 'block', width: '100%', marginTop: 2, padding: '1px 4px', border: 0, borderRadius: 3, background: 'var(--mu-bg-2)', boxShadow: `inset 2px 0 0 ${calendarColor(keyOf(e))}`, fontSize: 11, textAlign: 'left', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }}><span className="mu-mono" style={{ color: 'var(--mu-text-2)', fontSize: 10 }}>{fmtTime(e.occurrenceStart, tz)}</span> {e.title}</button>)}
            {evs.length > 3 && <span style={{ fontSize: 10.5, color: 'var(--mu-text-3)' }}>+{evs.length - 3} more</span>}
          </div>
        );
      })}
    </section>
  );
}

const HOUR_PX = 36;
/** Week and day views: a 24 h time grid per day. Select an empty hour to create an event there. */
function TimeGrid({ events, days, tz, onCreate }: { events: CalendarEvent[]; days: Date[]; tz: string; onCreate: (slot: { start: Date; zone: string }) => void }) {
  // The rows are hours of the zone the calendar is shown in, so a slot is that hour there.
  const zone = tz === 'local' ? myTimeZone() : tz;
  const pad = (n: number) => String(n).padStart(2, '0');
  return (
    <section className="mu-panel-scroll" aria-label={days.length === 1 ? 'Day' : 'Week'}>
      <div style={{ display: 'grid', gridTemplateColumns: `44px repeat(${days.length}, minmax(0, 1fr))`, position: 'sticky', top: 0, background: 'var(--mu-bg-1)', zIndex: 1, borderBottom: '1px solid var(--mu-line)' }}>
        <span />{days.map((d) => <span key={d.toISOString()} style={{ padding: '4px 6px', fontSize: 11.5, color: 'var(--mu-text-2)' }}>{d.toLocaleDateString([], { weekday: 'short', day: 'numeric' })}</span>)}
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: `44px repeat(${days.length}, minmax(0, 1fr))`, height: HOUR_PX * 24 }}>
        <div aria-hidden>{Array.from({ length: 24 }, (_, h) => <div key={h} className="mu-mono" style={{ height: HOUR_PX, fontSize: 10, color: 'var(--mu-text-3)', textAlign: 'right', paddingRight: 6 }}>{String(h).padStart(2, '0')}:00</div>)}</div>
        {days.map((d) => (
          <div key={d.toISOString()} style={{ position: 'relative', borderLeft: '1px solid var(--mu-line)' }}>
            {Array.from({ length: 24 }, (_, hour) => {
              const at = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(hour)}:00`;
              return <button key={hour} type="button" aria-label={`Create event on ${at.replace('T', ' at ')}`} onClick={() => onCreate({ start: new Date(fromZonedInput(at, zone)), zone })}
                style={{ display: 'block', width: '100%', height: HOUR_PX, border: 0, borderTop: '1px solid var(--mu-line)', background: 'transparent' }} />;
            })}
            {occurrencesOn(events, d, tz).map((e) => { const o = dayOffsets(e, tz); return (
              <button key={occKey(e)} type="button" onClick={() => selectOccurrence(e)} title={e.title}
                style={{ position: 'absolute', left: 2, right: 2, top: `${o.top * 100}%`, height: `${o.height * 100}%`, padding: '2px 4px', border: 0, borderRadius: 3, background: 'var(--mu-bg-2)', boxShadow: `inset 2px 0 0 ${calendarColor(keyOf(e))}`, textAlign: 'left', overflow: 'hidden', fontSize: 11 }}>
                <span className="mu-mono" style={{ display: 'block', fontSize: 10, color: 'var(--mu-text-2)' }}>{fmtTime(e.occurrenceStart, tz)}</span>{e.title}
              </button>
            ); })}
          </div>
        ))}
      </div>
      <p style={{ margin: 0, padding: '6px 10px', fontSize: 11.5, color: 'var(--mu-text-3)' }}>Select a time slot to create an event. Hours and events are shown in the time zone chosen above.</p>
    </section>
  );
}

function Agenda({ events, from, tz }: { events: CalendarEvent[]; from: Date; tz: string }) {
  const out = Array.from({ length: AGENDA_DAYS }, (_, i) => { const d = new Date(from.getFullYear(), from.getMonth(), from.getDate() + i); return { d, evs: occurrencesOn(events, d, tz) }; }).filter((x) => x.evs.length);
  if (!out.length) return <StateMessage title="Nothing scheduled" body="No events in these three weeks for the selected calendars." />;
  return <div className="mu-panel-scroll">{out.map(({ d, evs }) => <Section key={d.toISOString()} label={d.toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' })}>{evs.map((e) => <Row key={occKey(e)} onClick={() => selectOccurrence(e)} leading={<span style={{ width: 3, alignSelf: 'stretch', borderRadius: 2, background: calendarColor(keyOf(e)) }} />} title={e.title} sub={[e.location, e.channelId ? null : 'Personal'].filter(Boolean).join(' · ')} meta={fmtTime(e.occurrenceStart, tz)} />)}</Section>)}</div>;
}

/** The selected occurrence: when, where, my answer, who is coming, and (host, after it starts) who came. */
export function EventDetailsPanel() {
  const picked = useUi((s) => s.selectedOccurrence);
  // With nothing picked, the next occurrence (Events' empty state, as Guilded's event card).
  const soon = useMemo(() => { const now = new Date(); now.setMinutes(0, 0, 0); return { from: now.toISOString(), to: new Date(now.getTime() + 90 * 864e5).toISOString() }; }, []);
  const upcoming = useQuery({ queryKey: [...qk.eventsIn(soon.from, soon.to), 'next'], queryFn: () => services().calendar.listEvents(soon), enabled: !picked });
  const next = [...(upcoming.data ?? [])].filter((e) => Date.parse(e.occurrenceEnd) > Date.now()).sort((a, b) => Date.parse(a.occurrenceStart) - Date.parse(b.occurrenceStart))[0];
  const selected = picked ?? (next ? { eventId: next.id, occurrence: next.occurrenceStart } : null);
  const qc = useQueryClient();
  const [editing, setEditing] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // Another occurrence starts fresh: no editor or refusal carried over from the last one.
  const selectedKey = selected ? `${selected.eventId}@${selected.occurrence}` : '';
  const [shownKey, setShownKey] = useState(selectedKey);
  if (shownKey !== selectedKey) { setShownKey(selectedKey); setEditing(false); setProblem(null); }
  // The day around the occurrence, or (opened from a notification without one) the next 90 days.
  const range = useMemo(() => {
    const at = selected?.occurrence ? Date.parse(selected.occurrence) : Date.now();
    return { from: new Date(at - 864e5).toISOString(), to: new Date(at + (selected?.occurrence ? 1 : 90) * 864e5).toISOString() };
  }, [selected]);
  const query = useQuery({ queryKey: [...qk.eventsIn(range.from, range.to), 'details'], queryFn: () => services().calendar.listEvents(range), enabled: !!selected, refetchInterval: 60_000 });
  if (!selected) {
    if (upcoming.isError) return <StateMessage title="Couldn't load upcoming events" body="Choose an event in the calendar." action={<Button onClick={() => void upcoming.refetch()}>Retry</Button>} />;
    return upcoming.isPending ? null : <StateMessage title="No upcoming events" body="Choose an event in the calendar, or create one." />;
  }
  const answer = async (e: CalendarEvent, status: RsvpChoice) => {
    try {
      const mine = await services().calendar.setRsvp(e.id, e.occurrenceStart, status);
      // My answer shows at once; counts follow with the refresh.
      qc.setQueriesData<CalendarEvent[]>({ queryKey: qk.events }, (list) => (Array.isArray(list)
        ? list.map((x) => (x.id === e.id && x.occurrenceStart === e.occurrenceStart ? { ...x, myRsvp: mine.myRsvp, myWaitlistPosition: mine.myWaitlistPosition } : x))
        : list));
      setProblem(null);
    } catch (err) { setProblem(problemOf(err)); }
    await qc.invalidateQueries({ queryKey: qk.events });
    await qc.invalidateQueries({ queryKey: ['rsvps', e.id] });
  };
  const exportOne = async (e: CalendarEvent) => {
    try { downloadText(`${e.title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'event'}.ics`, await services().calendar.exportIcs([e.id]), 'text/calendar'); setProblem(null); }
    catch (err) { setProblem(problemOf(err)); }
  };
  return (
    <QueryState query={query}>
      {(events) => {
        const mine = events.filter((x) => x.id === selected.eventId);
        const at = selected.occurrence ? Date.parse(selected.occurrence) : NaN;
        const e = Number.isNaN(at) ? mine[0] : mine.find((x) => Date.parse(x.occurrenceStart) === at) ?? [...mine].sort((x, y) => Math.abs(Date.parse(x.occurrenceStart) - at) - Math.abs(Date.parse(y.occurrenceStart) - at))[0];
        if (!e) return <StateMessage title="Event not found" body="It may have been deleted or moved." />;
        const zonesShown = [...new Set(['local', e.timeZone, 'UTC'])];
        const full = e.participantLimit !== null && e.goingCount >= e.participantLimit && e.myRsvp !== 'going';
        const ended = Date.parse(e.occurrenceEnd) <= Date.now();
        return (
          <div className="mu-panel mu-panel-scroll" style={{ padding: 14, gap: 12 }}>
            <div>
              {!picked && <div className="mu-section-label" style={{ padding: 0 }}>Next up</div>}
              <div style={{ fontSize: 11, fontWeight: 600, color: calendarColor(keyOf(e)), textTransform: 'uppercase' }}>{e.channelId ? 'Calendar' : 'Personal'}{e.recurrence && ` · repeats ${e.recurrence.interval > 1 ? `every ${e.recurrence.interval} ` : ''}${e.recurrence.frequency}`}</div>
              <h2 style={{ margin: '3px 0', fontSize: 18, display: 'flex', alignItems: 'center', gap: 6 }}><span style={{ flex: 1 }}>{e.title}</span><IconButton icon={Download} label="Export to calendar app" onClick={() => void exportOne(e)} /><IconButton icon={Pencil} label="Edit event" onClick={() => setEditing(true)} /></h2>
              <div style={{ fontSize: 12.5, color: 'var(--mu-text-2)' }}>{new Date(e.occurrenceStart).toLocaleString([], { dateStyle: 'full', timeStyle: 'short' })} · {e.durationMinutes >= 60 ? `${+(e.durationMinutes / 60).toFixed(2)} h` : `${e.durationMinutes} min`}</div>
            </div>
            {e.channelId && <>
              {ended ? <p style={{ margin: 0, fontSize: 12.5, color: 'var(--mu-text-3)' }}>Ended</p> : <fieldset aria-label="RSVP" style={{ display: 'flex', flexWrap: 'wrap', gap: 6, border: 0, padding: 0, margin: 0 }}>
                <Button variant={e.myRsvp === 'going' || e.myRsvp === 'waitlisted' ? 'primary' : undefined} aria-pressed={e.myRsvp === 'going' || e.myRsvp === 'waitlisted'} onClick={() => void answer(e, 'going')}>{full && e.myRsvp !== 'waitlisted' ? 'Join waitlist' : 'Going'}</Button>
                <Button variant={e.myRsvp === 'maybe' ? 'primary' : undefined} aria-pressed={e.myRsvp === 'maybe'} onClick={() => void answer(e, 'maybe')}>Maybe</Button>
                <Button variant={e.myRsvp === 'declined' ? 'primary' : undefined} aria-pressed={e.myRsvp === 'declined'} onClick={() => void answer(e, 'declined')}>Can’t go</Button>
                {e.myRsvp && <Button variant="ghost" onClick={() => void answer(e, null)}>Withdraw answer</Button>}
              </fieldset>}
              <div style={{ fontSize: 12 }}>
                {e.myRsvp === 'waitlisted' && <strong style={{ color: 'var(--mu-warn)' }}>Waitlisted — place {e.myWaitlistPosition ?? '?'} · </strong>}
                {e.goingCount}{e.participantLimit !== null && ` of ${e.participantLimit}`} going · {e.maybeCount} maybe{e.waitlistCount > 0 && ` · ${e.waitlistCount} waiting`}
              </div>
            </>}
            {problem && <p role="alert" className="mu-error-text">{problem}</p>}
            {e.description && <p style={{ margin: 0, color: 'var(--mu-text-2)', whiteSpace: 'pre-wrap' }}>{e.description}</p>}
            <dl style={{ display: 'grid', gridTemplateColumns: 'auto 1fr', gap: '4px 12px', fontSize: 12, margin: 0 }}>
              {e.location && <><dt style={{ color: 'var(--mu-text-3)' }}>Location</dt><dd style={{ margin: 0 }}>{e.location}</dd></>}
              {zonesShown.map((z) => <Fragment key={z}><dt style={{ color: 'var(--mu-text-3)' }}>{z === 'local' ? 'Your time' : z === e.timeZone ? `${z} (event)` : z}</dt><dd className="mu-mono" style={{ margin: 0 }}>{fmtTime(e.occurrenceStart, z)}</dd></Fragment>)}
            </dl>
            {e.channelId && <Answers event={e} />}
            <EventEditorDialog open={editing} onOpenChange={setEditing} event={e} onSaved={(patch) => {
              // A moved series moves this occurrence by as much: keep showing it.
              if (patch.start === undefined) return;
              const moved = new Date(Date.parse(e.occurrenceStart) + Date.parse(patch.start) - Date.parse(e.start)).toISOString().replace('.000Z', 'Z');
              useUi.getState().set({ selectedOccurrence: { eventId: e.id, occurrence: moved } });
            }} />
          </div>
        );
      }}
    </QueryState>
  );
}

/** Who answered this occurrence, in line order; the host marks attendance once it has started. */
function Answers({ event: e }: { event: CalendarEvent }) {
  const qc = useQueryClient();
  const rsvps = useQuery({ queryKey: ['rsvps', e.id, e.occurrenceStart], queryFn: () => services().calendar.listRsvps(e.id, e.occurrenceStart), refetchInterval: 60_000 });
  const me = useMeFor(e.id).data;
  const owner = canManageStructure(useCommunities().data?.find((c) => c.id === e.communityId));
  const marks = !!me && (e.hostId === me.id || owner) && Date.parse(e.occurrenceStart) <= Date.now();
  const attendance = useQuery({ queryKey: ['attendance', e.id, e.occurrenceStart], queryFn: () => services().calendar.listAttendance(e.id, e.occurrenceStart), enabled: marks });
  const lists = rsvps.data;
  const users = useUsers(lists ? [...lists.going, ...lists.waitlist, ...lists.maybe, ...lists.declined] : []).data ?? [];
  const [problem, setProblem] = useState<string | null>(null);
  if (!lists) return null;
  const name = (id: string) => users.find((u) => u.id === id)?.displayName ?? 'A member';
  const mark = async (userId: string, attended: boolean) => {
    try { await services().calendar.setAttendance(e.id, e.occurrenceStart, userId, attended); setProblem(null); } catch (err) { setProblem(problemOf(err)); }
    await qc.invalidateQueries({ queryKey: ['attendance', e.id, e.occurrenceStart] });
  };
  const groups = [['Going', lists.going], ['Waiting', lists.waitlist], ['Maybe', lists.maybe], ['Can’t go', lists.declined]] as const;
  return (
    <div style={{ display: 'grid', gap: 8, fontSize: 12.5 }}>
      {groups.filter(([, ids]) => ids.length).map(([label, ids]) => (
        <section key={label}>
          <h3 style={{ margin: '0 0 4px', fontSize: 11, textTransform: 'uppercase', color: 'var(--mu-text-3)' }}>{label} ({ids.length})</h3>
          <ul aria-label={label} style={{ margin: 0, padding: 0, listStyle: 'none', display: 'grid', gap: 3 }}>
            {ids.map((id, i) => (
              <li key={id} style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                {label === 'Waiting' && <span className="mu-mono" style={{ color: 'var(--mu-text-3)' }}>{i + 1}.</span>}
                {label === 'Going' && marks
                  ? <label style={{ display: 'flex', gap: 6, alignItems: 'center' }}><input type="checkbox" aria-label={`${name(id)} attended`} checked={attendance.data?.includes(id) ?? false} disabled={!attendance.data} onChange={(ev) => void mark(id, ev.target.checked)} />{name(id)}</label>
                  : <span>{name(id)}</span>}
              </li>
            ))}
          </ul>
        </section>
      ))}
      {marks && lists.going.length > 0 && <p style={{ margin: 0, fontSize: 11.5, color: 'var(--mu-text-3)' }}>Tick who attended this occurrence.</p>}
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
    </div>
  );
}

const HOUR = 3_600_000;
/** The UTC hour an hour cell stands for (in zones offset by part of an hour, the UTC hour it starts in). */
const utcHour = (local: Date) => Math.floor(local.getTime() / HOUR) * HOUR;
const mondayOf = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate() - ((d.getDay() + 6) % 7));

/** Scheduling: how many members of a scheduling channel are free each hour of a week, in my time. */
export function AvailabilityPanel({ channel }: { channel?: Channel }) {
  const scheduling = useChannelsOfType('scheduling');
  const [picked, setPicked] = useState('');
  const channelId = channel?.id ?? picked;
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: 12, gap: 10 }}>
      {!channel && (
        <label style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}>Scheduling channel
          <select className="mu-input" value={picked} onChange={(e) => setPicked(e.target.value)}>
            <option value="">Choose…</option>
            {scheduling.map((c) => <option key={c.channel.id} value={c.channel.id}>{c.channel.name} · {c.community.name}</option>)}
          </select>
        </label>
      )}
      {channelId ? <AvailabilityWeek key={channelId} channelId={channelId} communityId={channel?.communityId ?? scheduling.find((c) => c.channel.id === channelId)?.community.id} />
        : <StateMessage title="Find a time" body={scheduling.length ? 'Choose a scheduling channel to see when members are free.' : 'None of your communities has a scheduling channel yet.'} />}
    </div>
  );
}

function AvailabilityWeek({ channelId, communityId }: { channelId: string; communityId?: string | null }) {
  const qc = useQueryClient();
  const [week, setWeek] = useState(() => mondayOf(new Date()));
  const [scheduling, setScheduling] = useState<Date | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  // Scheduling here makes an event in this community: its calendars only.
  const calendars = useChannelsOfType('calendar').filter((c) => c.community.id === communityId);
  const days = Array.from({ length: 7 }, (_, i) => new Date(week.getFullYear(), week.getMonth(), week.getDate() + i));
  const from = week.toISOString();
  const to = new Date(week.getFullYear(), week.getMonth(), week.getDate() + 7).toISOString();
  const query = useAvailability(channelId, from, to);
  const toggle = async (hour: number, free: boolean) => {
    try { await services().calendar.setAvailability(channelId, [new Date(hour).toISOString()], free); setProblem(null); } catch (e) { setProblem(problemOf(e)); }
    await qc.invalidateQueries({ queryKey: ['availability', channelId] });
  };
  const move = (dir: number) => setWeek(new Date(week.getFullYear(), week.getMonth(), week.getDate() + dir * 7));
  return (
    <>
      <div role="toolbar" aria-label="Week" style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
        <IconButton icon={ChevronLeft} label="Previous week" onClick={() => move(-1)} />
        <Button onClick={() => setWeek(mondayOf(new Date()))}>This week</Button>
        <IconButton icon={ChevronRight} label="Next week" onClick={() => move(1)} />
        <strong>Week of {week.toLocaleDateString([], { month: 'short', day: 'numeric', year: 'numeric' })}</strong>
        <span style={{ flex: 1 }} />
        <span style={{ fontSize: 11.5, color: 'var(--mu-text-3)' }}>Your time. Select an hour to mark yourself free or not.</span>
      </div>
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <QueryState query={query}>
        {(a) => {
          const byHour = new Map(a.slots.map((sl) => [Date.parse(sl.hour), sl]));
          const now = Date.now();
          const best = a.slots.filter((sl) => Date.parse(sl.hour) > now && sl.availableCount > 0).sort((x, y) => y.availableCount - x.availableCount || x.hour.localeCompare(y.hour)).slice(0, 3);
          return (
            <>
              <section aria-label="Availability" style={{ display: 'grid', gridTemplateColumns: `44px repeat(7, minmax(0, 1fr))`, gap: 2, fontSize: 10.5 }}>
                <span />{days.map((d) => <span key={d.toISOString()} style={{ textAlign: 'center', color: 'var(--mu-text-3)' }}>{d.toLocaleDateString([], { weekday: 'short', day: 'numeric' })}</span>)}
                {Array.from({ length: 24 }, (_, h) => [
                  <span key={`h${h}`} className="mu-mono" style={{ color: 'var(--mu-text-3)' }}>{String(h).padStart(2, '0')}:00</span>,
                  ...days.map((d) => {
                    const cell = (at: Date, which = '') => {
                      const hour = utcHour(at);
                      const slot = byHour.get(hour);
                      const count = slot?.availableCount ?? 0;
                      const mine = slot?.mine ?? false;
                      const alpha = 0.06 + (a.memberCount ? count / a.memberCount : 0) * 0.8;
                      return <button key={hour} type="button" aria-pressed={mine}
                        aria-label={`${d.toLocaleDateString([], { weekday: 'short', day: 'numeric' })} ${String(h).padStart(2, '0')}:00${which}, ${count} of ${a.memberCount} free${mine ? ', including you' : ''}`}
                        onClick={() => void toggle(hour, !mine)}
                        style={{ minWidth: 0, height: 20, borderRadius: 3, border: `1px solid ${mine ? 'var(--mu-text)' : 'transparent'}`, background: `oklch(var(--mu-accent-l) var(--mu-accent-c) var(--mu-h) / ${alpha.toFixed(2)})`, fontSize: 10 }}>{count || ''}</button>;
                    };
                    const local = new Date(d.getFullYear(), d.getMonth(), d.getDate(), h);
                    // A clock change: an hour the clocks skip has no cell, one they repeat has two.
                    if (local.getHours() !== h) return <span key={`${d.getDate()}-${h}`} title="Skipped by the clock change" style={{ height: 20 }} />;
                    const again = new Date(local.getTime() + HOUR);
                    if (again.getHours() === h && again.getDate() === local.getDate()) {
                      return <span key={`${d.getDate()}-${h}`} style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 1 }}>{cell(local, ' (first)')}{cell(again, ' (second)')}</span>;
                    }
                    return <Fragment key={`${d.getDate()}-${h}`}>{cell(local)}</Fragment>;
                  }),
                ])}
              </section>
              <Section label="Suggested times">
                {best.length > 0 && !calendars.length && <p style={{ margin: '4px 0', fontSize: 12, color: 'var(--mu-text-3)' }}>This community has no calendar channel</p>}
                {best.length ? (
                  <ul aria-label="Suggested times" style={{ margin: 0, padding: 0, listStyle: 'none' }}>
                    {best.map((sl) => (
                      <li key={sl.hour}><Row leading={<Sparkles size={16} color="var(--mu-accent)" aria-hidden />} title={new Date(sl.hour).toLocaleString([], { weekday: 'long', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })} sub={`${sl.availableCount} of ${a.memberCount} free`}
                        trailing={<Button variant="primary" disabled={!calendars.length} onClick={() => setScheduling(new Date(sl.hour))}>Schedule</Button>} /></li>
                    ))}
                  </ul>
                ) : <p style={{ margin: '4px 0', fontSize: 12, color: 'var(--mu-text-3)' }}>Nobody has marked a free hour ahead in this week yet.</p>}
              </Section>
            </>
          );
        }}
      </QueryState>
      <EventEditorDialog open={scheduling !== null} onOpenChange={(o) => { if (!o) setScheduling(null); }} defaultStart={scheduling ?? undefined}
        defaultChannelId={calendars[0]?.channel.id} calendarIds={calendars.map((c) => c.channel.id)} />
    </>
  );
}
