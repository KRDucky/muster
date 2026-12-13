import { useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { useQueryClient } from '@tanstack/react-query';
import type { CalendarEvent, EventInput, Recurrence } from '@/types/models';
import { services } from '@/services/container';
import { qk } from '@/hooks/queries';
import { problemOf } from '@/lib/problem';
import { useUi } from '@/stores/uiStore';
import { Button } from '@/components/ui/primitives';
import { useSignedInServers } from '@/components/ui/ServerPicker';
import { COMMON_ZONES, fromZonedInput, myTimeZone, toZonedInput, validateEventInput } from './dates';
import { useChannelsOfType } from './calendars';

/** Create (event undefined) or edit an event series. Delete is offered when editing. */
export function EventEditorDialog({ open, onOpenChange, event, defaultStart, defaultTimeZone, defaultChannelId, calendarIds, onSaved }: {
  open: boolean; onOpenChange: (o: boolean) => void; event?: CalendarEvent; defaultStart?: Date; defaultTimeZone?: string; defaultChannelId?: string;
  /** Offer only these calendar channels (and no personal calendar) for a new event. */
  calendarIds?: string[];
  /** After an edit is saved, with the fields it sent. */
  onSaved?: (patch: Partial<EventInput>) => void;
}) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(560px, 94vw)', padding: 16, gap: 10 }} aria-describedby={undefined}>
          {open && <EventForm event={event} defaultStart={defaultStart} defaultTimeZone={defaultTimeZone} defaultChannelId={defaultChannelId} calendarIds={calendarIds} onSaved={onSaved} onDone={() => onOpenChange(false)} />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

type Ends = 'never' | 'on' | 'after';
/** Field values compared regardless of key order (a repeat rule is an object). */
const same = (a: unknown, b: unknown) => {
  const norm = (v: unknown) => (v && typeof v === 'object' ? Object.entries(v).sort(([x], [y]) => x.localeCompare(y)) : v);
  return JSON.stringify(norm(a)) === JSON.stringify(norm(b));
};
const FIELDS = ['title', 'description', 'location', 'start', 'durationMinutes', 'timeZone', 'recurrence', 'participantLimit'] as const;
const zoneChoices = (current: string) => [...new Set([current, myTimeZone(), ...COMMON_ZONES])];

function EventForm({ event, defaultStart, defaultTimeZone, defaultChannelId, calendarIds, onSaved, onDone }: { event?: CalendarEvent; defaultStart?: Date; defaultTimeZone?: string; defaultChannelId?: string; calendarIds?: string[]; onSaved?: (patch: Partial<EventInput>) => void; onDone: () => void }) {
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const allCalendars = useChannelsOfType('calendar');
  const calendars = calendarIds ? allCalendars.filter((c) => calendarIds.includes(c.channel.id)) : allCalendars;
  const signedIn = useSignedInServers();
  const servers = calendarIds ? [] : signedIn;
  const [initial] = useState(() => {
    const tz = event?.timeZone ?? defaultTimeZone ?? myTimeZone();
    const r = event?.recurrence ?? null;
    return {
      title: event?.title ?? '', description: event?.description ?? '', location: event?.location ?? '', tz,
      start: toZonedInput(event?.start ?? (defaultStart ?? new Date()).toISOString(), tz), hours: String((event?.durationMinutes ?? 120) / 60),
      limit: event?.participantLimit ? String(event.participantLimit) : '', target: defaultChannelId ?? '',
      repeats: (r?.frequency ?? 'never') as 'never' | 'daily' | 'weekly' | 'monthly', every: String(r?.interval ?? 1),
      ends: (r?.until ? 'on' : r?.count ? 'after' : 'never') as Ends, lastDay: r?.until ? toZonedInput(r.until, tz).slice(0, 10) : '', count: String(r?.count ?? 10),
    };
  });
  const [f, setF] = useState(initial);
  // An edit keeps the stored start and end day unless the field (or the zone it is read in) changed.
  const kept = (field: 'start' | 'lastDay') => !!event && f[field] === initial[field] && f.tz === initial.tz;
  const [submitted, setSubmitted] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const target = f.target || calendars[0]?.channel.id || `server:${servers[0]?.id ?? ''}`;
  const recurrence: Recurrence = f.repeats === 'never' ? null : {
    frequency: f.repeats, interval: Math.max(1, Math.round(Number(f.every) || 1)),
    // The last moment an occurrence may start: the end of the chosen day in the event's zone.
    until: f.ends === 'on' && f.lastDay ? (kept('lastDay') && event?.recurrence?.until ? event.recurrence.until : fromZonedInput(`${f.lastDay}T23:59`, f.tz)) : null,
    count: f.ends === 'after' ? Math.max(1, Math.round(Number(f.count) || 1)) : null,
  };
  const input: EventInput = {
    title: f.title, description: f.description, location: f.location, start: kept('start') ? event!.start : fromZonedInput(f.start, f.tz), durationMinutes: Math.round(Number(f.hours) * 60),
    timeZone: f.tz, recurrence, participantLimit: f.limit ? Number(f.limit) : null,
  };
  const errors = validateEventInput(input);
  const err = (k: keyof typeof errors) => (submitted && errors[k] ? <span role="alert" className="mu-error-text" style={{ fontSize: 11.5, fontWeight: 400 }}>{errors[k]}</span> : null);
  const done = async (msg: string) => { await qc.invalidateQueries({ queryKey: qk.events }); toast(msg); onDone(); };
  const save = async () => {
    setSubmitted(true);
    if (Object.keys(errors).length) return;
    try {
      if (event) {
        // Only what changed: the server checks the result as a whole, and untouched fields stay as they are.
        const patch: Partial<EventInput> = {};
        for (const k of FIELDS) if (!same(input[k], event[k])) (patch as Record<string, unknown>)[k] = input[k];
        if (Object.keys(patch).length) await services().calendar.updateEvent(event.id, patch);
        onSaved?.(patch);
        await done('Event updated.');
      } else {
        await services().calendar.createEvent(target.startsWith('server:') ? { serverId: target.slice(7) } : { channelId: target }, input);
        await done('Event created.');
      }
    } catch (e) { setProblem(problemOf(e)); }
  };
  const label = { display: 'grid', gap: 4, fontSize: 12, fontWeight: 600 } as const;
  const row = { display: 'grid', gridTemplateColumns: 'minmax(0, 2fr) minmax(0, 1fr)', gap: 8 } as const;
  return (
    <form style={{ display: 'grid', gap: 10 }} noValidate onSubmit={(e) => { e.preventDefault(); void save(); }}>
      <Dialog.Title style={{ margin: 0, fontSize: 15 }}>{event ? 'Edit event' : 'New event'}</Dialog.Title>
      {event?.recurrence && <p style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-2)' }}>Changes apply to every occurrence of this event.</p>}
      <label style={label}>Title<input className="mu-input" maxLength={200} aria-invalid={submitted && !!errors.title} value={f.title} onChange={(e) => setF({ ...f, title: e.target.value })} />{err('title')}</label>
      {!event && <label style={label}>Calendar<select className="mu-input" value={target} onChange={(e) => setF({ ...f, target: e.target.value })}>
        {calendars.map((c) => <option key={c.channel.id} value={c.channel.id}>{c.channel.name} · {c.community.name}</option>)}
        {servers.map((s) => <option key={s.id} value={`server:${s.id}`}>Personal · {s.host}</option>)}
      </select></label>}
      <div style={row}>
        <label style={label}>Starts ({f.tz})<input className="mu-input" type="datetime-local" aria-invalid={submitted && !!errors.start} value={f.start} onChange={(e) => setF({ ...f, start: e.target.value })} />{err('start')}</label>
        <label style={label}>Hours<input className="mu-input" type="number" min={0.25} step={0.25} aria-invalid={submitted && !!errors.durationMinutes} value={f.hours} onChange={(e) => setF({ ...f, hours: e.target.value })} />{err('durationMinutes')}</label>
      </div>
      <label style={label}>Event time zone<select className="mu-input" value={f.tz} onChange={(e) => setF({ ...f, tz: e.target.value })}>{zoneChoices(f.tz).map((z) => <option key={z} value={z}>{z}</option>)}</select></label>
      <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'end' }}>
        <label style={label}>Repeats<select className="mu-input" value={f.repeats} onChange={(e) => setF({ ...f, repeats: e.target.value as typeof f.repeats })}><option value="never">Never</option><option value="daily">Daily</option><option value="weekly">Weekly</option><option value="monthly">Monthly</option></select></label>
        {f.repeats !== 'never' && <>
          <label style={label}>Every<input className="mu-input" type="number" min={1} max={99} style={{ width: 70 }} value={f.every} onChange={(e) => setF({ ...f, every: e.target.value })} /></label>
          <label style={label}>Ends<select className="mu-input" value={f.ends} onChange={(e) => setF({ ...f, ends: e.target.value as Ends })}><option value="never">Never</option><option value="on">On a day</option><option value="after">After a number of times</option></select></label>
          {f.ends === 'on' && <label style={label}>Last day<input className="mu-input" type="date" value={f.lastDay} onChange={(e) => setF({ ...f, lastDay: e.target.value })} /></label>}
          {f.ends === 'after' && <label style={label}>Occurrences<input className="mu-input" type="number" min={1} max={1000} style={{ width: 80 }} value={f.count} onChange={(e) => setF({ ...f, count: e.target.value })} /></label>}
        </>}
      </div>
      <div style={row}>
        <label style={label}>Location or voice room<input className="mu-input" maxLength={200} value={f.location} onChange={(e) => setF({ ...f, location: e.target.value })} /></label>
        <label style={label}>Participant limit<input className="mu-input" type="number" min={1} placeholder="None" aria-invalid={submitted && !!errors.participantLimit} value={f.limit} onChange={(e) => setF({ ...f, limit: e.target.value })} />{err('participantLimit')}</label>
      </div>
      <label style={label}>Description<textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={3} maxLength={4000} value={f.description} onChange={(e) => setF({ ...f, description: e.target.value })} /></label>
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        {event && <Button variant="danger" onClick={async () => { if (window.confirm(`Delete “${event.title}” and all its occurrences?`)) { try { await services().calendar.deleteEvent(event.id); await done('Event deleted.'); } catch (e) { setProblem(problemOf(e)); } } }}>Delete</Button>}
        <span style={{ flex: 1 }} />
        <Dialog.Close asChild><Button>Cancel</Button></Dialog.Close>
        <Button variant="primary" type="submit">{event ? 'Save changes' : 'Create event'}</Button>
      </div>
    </form>
  );
}
