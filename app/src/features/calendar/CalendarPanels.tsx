import { Fragment, useMemo, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { IDockviewPanelProps } from 'dockview-react';
import { ChevronLeft, ChevronRight, Download, Pencil, Plus, Sparkles } from 'lucide-react';
import type { CalendarEvent, Rsvp } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { services } from '@/services/container';
import { downloadText } from '@/lib/download';
import { qk, useAvailability, useEvents } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Button, Chip, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { dayOffsets, expandOccurrences, monthGrid, rangeDays } from './dates';
import { EventEditorDialog } from './EventEditorDialog';

const CAL_COLOR: Record<string, string> = { Community: 'var(--mu-accent)', 'Star Citizen': 'oklch(0.74 0.11 250)', 'Arma Reforger': 'oklch(0.74 0.11 130)', 'Helldivers 2': 'oklch(0.8 0.12 85)', Blockhaus: 'oklch(0.74 0.1 165)', Personal: 'oklch(0.74 0.11 320)' };
const TIMEZONES = ['local', 'UTC', 'America/New_York', 'America/Los_Angeles', 'Asia/Tokyo'] as const;
type View = NonNullable<ModuleParams['calendarView']>;

const fmtTime = (iso: string, tz: string) => new Date(iso).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', ...(tz === 'local' ? {} : { timeZone: tz }) });

/** Month / week / day / agenda over the aggregated personal + community calendars. */
export function CalendarPanel({ params, api }: IDockviewPanelProps<ModuleParams>) {
  const query = useEvents();
  const [view, setView] = useState<View>(params.calendarView ?? 'month');
  const [cursor, setCursor] = useState(new Date(2026, 11, 1));
  const [tz, setTz] = useState<string>('local');
  const [hidden, setHidden] = useState<Set<string>>(new Set());
  const [creating, setCreating] = useState<Date | null>(null);
  const selectEvent = (id: string) => useUi.getState().set({ selectedEventId: id });
  const changeView = (v: View) => { setView(v); api.updateParameters({ calendarView: v }); };
  const step = (dir: number) => { const d = new Date(cursor); if (view === 'month') d.setMonth(d.getMonth() + dir); else d.setDate(d.getDate() + dir * (view === 'day' ? 1 : 7)); setCursor(d); };

  return (
    <div className="mu-panel">
      <div role="toolbar" aria-label="Calendar" style={{ display: 'flex', flexWrap: 'wrap', gap: 6, alignItems: 'center', padding: '8px 10px', borderBottom: '1px solid var(--mu-line)' }}>
        <IconButton icon={ChevronLeft} label="Previous" onClick={() => step(-1)} />
        <Button onClick={() => setCursor(new Date())}>Today</Button>
        <IconButton icon={ChevronRight} label="Next" onClick={() => step(1)} />
        <strong style={{ margin: '0 6px' }}>{view === 'day' ? cursor.toLocaleDateString([], { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' }) : view === 'week' ? `Week of ${rangeDays(cursor, 'week')[0]!.toLocaleDateString([], { month: 'short', day: 'numeric', year: 'numeric' })}` : cursor.toLocaleDateString([], { month: 'long', year: 'numeric' })}</strong>
        <span style={{ flex: 1 }} />
        <Segmented label="View" value={view} onChange={changeView} options={[{ value: 'month', label: 'Month' }, { value: 'week', label: 'Week' }, { value: 'day', label: 'Day' }, { value: 'agenda', label: 'Agenda' }]} />
        <select className="mu-input" aria-label="Time zone" value={tz} onChange={(e) => setTz(e.target.value)}>{TIMEZONES.map((z) => <option key={z} value={z}>{z === 'local' ? 'Local time' : z}</option>)}</select>
        <Button icon={Plus} onClick={() => setCreating(cursor)}>New event</Button>
        <IconButton icon={Download} label="Export iCalendar (.ics)" onClick={async () => { const ics = await services().calendar.exportIcs((query.data ?? []).map((e) => e.id)); downloadText('muster-events.ics', ics, 'text/calendar'); }} />
      </div>
      <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }}>
        {Object.keys(CAL_COLOR).map((c) => <Chip key={c} pressed={!hidden.has(c)} onClick={() => { const n = new Set(hidden); n.has(c) ? n.delete(c) : n.add(c); setHidden(n); }}><span style={{ display: 'inline-block', width: 8, height: 8, borderRadius: 2, background: CAL_COLOR[c], marginRight: 5 }} />{c}</Chip>)}
      </div>
      <QueryState query={query}>
        {(events) => {
          const visible = events.filter((e) => !hidden.has(e.calendar));
          if (view === 'agenda') return <Agenda events={visible} from={cursor} tz={tz} onSelect={selectEvent} />;
          if (view === 'month') return <Month events={visible} cursor={cursor} tz={tz} onSelect={selectEvent} />;
          return <TimeGrid events={visible} days={rangeDays(cursor, view)} tz={tz} onSelect={selectEvent} onCreate={setCreating} />;
        }}
      </QueryState>
      <EventEditorDialog open={creating !== null} onOpenChange={(o) => { if (!o) setCreating(null); }} defaultStart={creating ?? undefined} />
    </div>
  );
}

function Month({ events, cursor, tz, onSelect }: { events: CalendarEvent[]; cursor: Date; tz: string; onSelect: (id: string) => void }) {
  const days = useMemo(() => monthGrid(cursor), [cursor]);
  return (
    <div role="grid" aria-label="Month" style={{ flex: 1, minHeight: 0, display: 'grid', gridTemplateColumns: 'repeat(7, minmax(0, 1fr))', gridTemplateRows: `repeat(${days.length / 7}, minmax(0, 1fr))` }}>
      {days.map(({ date, inMonth }) => {
        const evs = expandOccurrences(events, date);
        return (
          <div role="gridcell" key={date.toISOString()} style={{ borderRight: '1px solid var(--mu-line)', borderBottom: '1px solid var(--mu-line)', padding: 4, minHeight: 0, overflow: 'hidden', background: inMonth ? undefined : 'var(--mu-bg-0)' }}>
            <span className="mu-mono" style={{ fontSize: 11.5, color: inMonth ? 'var(--mu-text)' : 'var(--mu-text-3)' }}>{date.getDate()}</span>
            {evs.slice(0, 3).map((e) => <button key={e.id} type="button" onClick={() => onSelect(e.id)} style={{ display: 'block', width: '100%', marginTop: 2, padding: '1px 4px', border: 0, borderRadius: 3, background: 'var(--mu-bg-2)', boxShadow: `inset 2px 0 0 ${CAL_COLOR[e.calendar]}`, fontSize: 11, textAlign: 'left', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }}><span className="mu-mono" style={{ color: 'var(--mu-text-2)', fontSize: 10 }}>{fmtTime(e.start, tz)}</span> {e.title}</button>)}
          </div>
        );
      })}
    </div>
  );
}

const HOUR_PX = 36;
/** Week and day views: a 24 h time grid per day. Click an empty slot to create an event there. */
function TimeGrid({ events, days, tz, onSelect, onCreate }: { events: CalendarEvent[]; days: Date[]; tz: string; onSelect: (id: string) => void; onCreate: (d: Date) => void }) {
  return (
    <div className="mu-panel-scroll" role="region" aria-label={days.length === 1 ? 'Day' : 'Week'}>
      <div style={{ display: 'grid', gridTemplateColumns: `44px repeat(${days.length}, minmax(0, 1fr))`, position: 'sticky', top: 0, background: 'var(--mu-bg-1)', zIndex: 1, borderBottom: '1px solid var(--mu-line)' }}>
        <span />{days.map((d) => <span key={d.toISOString()} style={{ padding: '4px 6px', fontSize: 11.5, color: 'var(--mu-text-2)' }}>{d.toLocaleDateString([], { weekday: 'short', day: 'numeric' })}</span>)}
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: `44px repeat(${days.length}, minmax(0, 1fr))`, height: HOUR_PX * 24 }}>
        <div aria-hidden>{Array.from({ length: 24 }, (_, h) => <div key={h} className="mu-mono" style={{ height: HOUR_PX, fontSize: 10, color: 'var(--mu-text-3)', textAlign: 'right', paddingRight: 6 }}>{String(h).padStart(2, '0')}:00</div>)}</div>
        {days.map((d) => (
          <div key={d.toISOString()} style={{ position: 'relative', borderLeft: '1px solid var(--mu-line)' }}>
            {Array.from({ length: 24 }, (_, hour) => {
              const start = new Date(d.getFullYear(), d.getMonth(), d.getDate(), hour);
              return <button key={hour} type="button" aria-label={`Create event at ${start.toLocaleString()}`}
                onClick={() => onCreate(start)}
                style={{ display: 'block', width: '100%', height: HOUR_PX, border: 0, borderTop: '1px solid var(--mu-line)', background: 'transparent' }} />;
            })}
            {expandOccurrences(events, d).map((e) => { const o = dayOffsets(e); return (
              <button key={e.id} type="button" onClick={() => onSelect(e.id)} title={e.title}
                style={{ position: 'absolute', left: 2, right: 2, top: `${o.top * 100}%`, height: `${o.height * 100}%`, padding: '2px 4px', border: 0, borderRadius: 3, background: 'var(--mu-bg-2)', boxShadow: `inset 2px 0 0 ${CAL_COLOR[e.calendar]}`, textAlign: 'left', overflow: 'hidden', fontSize: 11 }}>
                <span className="mu-mono" style={{ display: 'block', fontSize: 10, color: 'var(--mu-text-2)' }}>{fmtTime(e.start, tz)}</span>{e.title}
              </button>
            ); })}
          </div>
        ))}
      </div>
      <p style={{ margin: 0, padding: '6px 10px', fontSize: 11.5, color: 'var(--mu-text-3)' }}>Select a time slot to create an event.</p>
    </div>
  );
}

function Agenda({ events, from, days = 21, tz, onSelect }: { events: CalendarEvent[]; from: Date; days?: number; tz: string; onSelect: (id: string) => void }) {
  const out = Array.from({ length: days }, (_, i) => { const d = new Date(from); d.setDate(from.getDate() + i); return { d, evs: expandOccurrences(events, d) }; }).filter((x) => x.evs.length);
  if (!out.length) return <StateMessage title="Nothing scheduled" body="No events in this range for the selected calendars." />;
  return <div className="mu-panel-scroll">{out.map(({ d, evs }) => <Section key={d.toISOString()} label={d.toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' })}>{evs.map((e) => <Row key={e.id} onClick={() => onSelect(e.id)} leading={<span style={{ width: 3, alignSelf: 'stretch', borderRadius: 2, background: CAL_COLOR[e.calendar] }} />} title={e.title} sub={`${e.calendar} · ${e.location}`} meta={fmtTime(e.start, tz)} />)}</Section>)}</div>;
}

export function EventDetailsPanel() {
  const query = useEvents();
  const qc = useQueryClient();
  const selected = useUi((s) => s.selectedEventId);
  const [editing, setEditing] = useState(false);
  const setRsvp = async (id: string, r: Rsvp) => { await services().calendar.setRsvp(id, r); await qc.invalidateQueries({ queryKey: qk.events }); };
  return (
    <QueryState query={query}>
      {(events) => {
        const e = events.find((x) => x.id === selected) ?? events[0];
        if (!e) return <StateMessage title="No event selected" body="Choose an event in the calendar." />;
        const full = e.participantLimit !== null && e.goingCount >= e.participantLimit && e.myRsvp !== 'going';
        return (
          <div className="mu-panel mu-panel-scroll" style={{ padding: 14, gap: 12 }}>
            <div><div style={{ fontSize: 11, fontWeight: 600, color: CAL_COLOR[e.calendar], textTransform: 'uppercase' }}>{e.calendar}{e.recurrence !== 'none' && ` · repeats ${e.recurrence}`}</div><h2 style={{ margin: '3px 0', fontSize: 18, display: 'flex', alignItems: 'center', gap: 6 }}><span style={{ flex: 1 }}>{e.title}</span><IconButton icon={Pencil} label="Edit event" onClick={() => setEditing(true)} /></h2><div style={{ fontSize: 12.5, color: 'var(--mu-text-2)' }}>{new Date(e.start).toLocaleString([], { dateStyle: 'full', timeStyle: 'short' })} · {e.durationMinutes / 60} h</div></div>
            <Segmented label="RSVP" value={e.myRsvp ?? 'none'} onChange={(v) => void setRsvp(e.id, v === 'none' ? null : (v as Rsvp))} options={[{ value: 'going', label: full ? 'Full · waitlist' : 'Going' }, { value: 'maybe', label: 'Maybe' }, { value: 'declined', label: 'Can’t go' }]} />
            <div style={{ fontSize: 12 }}>{e.goingCount} going · {e.maybeCount} maybe {e.participantLimit && `· limit ${e.participantLimit}`}</div>
            <p style={{ margin: 0, color: 'var(--mu-text-2)' }}>{e.description}</p>
            <dl style={{ display: 'grid', gridTemplateColumns: 'auto 1fr', gap: '4px 12px', fontSize: 12, margin: 0 }}>
              <dt style={{ color: 'var(--mu-text-3)' }}>Location</dt><dd style={{ margin: 0 }}>{e.location}</dd>
              {TIMEZONES.map((z) => <Fragment key={z}><dt style={{ color: 'var(--mu-text-3)' }}>{z === 'local' ? 'Your time' : z}</dt><dd className="mu-mono" style={{ margin: 0 }}>{fmtTime(e.start, z)}</dd></Fragment>)}
            </dl>
            <EventEditorDialog open={editing} onOpenChange={setEditing} event={e} />
          </div>
        );
      }}
    </QueryState>
  );
}

/** Scheduling: member availability heatmap with suggested slots that create calendar events. */
export function AvailabilityPanel() {
  const groupId = 'vgc-sc';
  const query = useAvailability(groupId);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: 12 }}>
      <QueryState query={query}>
        {(slots) => {
          const days = [...new Set(slots.map((s) => s.day))];
          const hours = [...new Set(slots.map((s) => s.hour))];
          const best = [...slots].sort((a, b) => b.availableCount - a.availableCount).slice(0, 3);
          return (
            <>
              <div role="grid" aria-label="Availability" style={{ display: 'grid', gridTemplateColumns: `52px repeat(${days.length}, minmax(0, 1fr))`, gap: 2, fontSize: 10.5 }}>
                <span />{days.map((d) => <span key={d} style={{ textAlign: 'center', color: 'var(--mu-text-3)' }}>{d}</span>)}
                {hours.map((h) => [<span key={`h${h}`} className="mu-mono" style={{ color: 'var(--mu-text-3)' }}>{h}:00</span>, ...days.map((d) => {
                  const s = slots.find((x) => x.day === d && x.hour === h)!;
                  const a = 0.08 + (s.availableCount / s.memberCount) * 0.75;
                  return <button key={`${d}${h}`} type="button" role="gridcell" aria-label={`${d} ${h}:00, ${s.availableCount} of ${s.memberCount} available${s.mine ? ', including you' : ''}`} aria-pressed={s.mine} onClick={async () => { await services().calendar.toggleMyAvailability(groupId, d, h); await qc.invalidateQueries({ queryKey: qk.availability(groupId) }); }} style={{ height: 24, borderRadius: 3, border: `1px solid ${s.mine ? 'var(--mu-text)' : 'transparent'}`, background: `oklch(var(--mu-accent-l) var(--mu-accent-c) var(--mu-h) / ${a.toFixed(2)})`, fontSize: 10 }}>{s.availableCount}</button>;
                })])}
              </div>
              <Section label="Suggested times">
                {best.map((s) => <Row key={`${s.day}${s.hour}`} leading={<Sparkles size={16} color="var(--mu-accent)" aria-hidden />} title={`${s.day} at ${s.hour}:00`} sub={`${s.availableCount} of ${s.memberCount} free`} trailing={<Button variant="primary" onClick={async () => { await services().calendar.createEvent({ title: 'Fleet Week rehearsal', description: 'Scheduled from availability.', communityId: 'vgc', calendar: 'Star Citizen', start: new Date().toISOString(), durationMinutes: 120, recurrence: 'none', location: 'Fleet Comms', hostId: 'kestrel', participantLimit: 24 }); await qc.invalidateQueries({ queryKey: qk.events }); toast('Event created and invitations queued.'); }}>Schedule</Button>} />)}
              </Section>
            </>
          );
        }}
      </QueryState>
    </div>
  );
}
