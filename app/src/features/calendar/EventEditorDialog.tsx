import { useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { useQueryClient } from '@tanstack/react-query';
import type { CalendarEvent, EventInput } from '@/types/models';
import { services } from '@/services/container';
import { qk } from '@/hooks/queries';
import { problemOf } from '@/lib/problem';
import { useUi } from '@/stores/uiStore';
import { Button } from '@/components/ui/primitives';
import { useSignedInServers } from '@/components/ui/ServerPicker';
import { fromZonedInput, myTimeZone, toZonedInput, validateEventInput } from './dates';
import { useChannelsOfType } from './calendars';

/** Create (event undefined) or edit an event series. Delete is offered when editing. */
export function EventEditorDialog({ open, onOpenChange, event, defaultStart, defaultChannelId }: { open: boolean; onOpenChange: (o: boolean) => void; event?: CalendarEvent; defaultStart?: Date; defaultChannelId?: string }) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(560px, 94vw)', padding: 16, gap: 10 }} aria-describedby={undefined}>
          {open && <EventForm event={event} defaultStart={defaultStart} defaultChannelId={defaultChannelId} onDone={() => onOpenChange(false)} />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function EventForm({ event, defaultStart, defaultChannelId, onDone }: { event?: CalendarEvent; defaultStart?: Date; defaultChannelId?: string; onDone: () => void }) {
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const calendars = useChannelsOfType('calendar');
  const servers = useSignedInServers();
  const tz = event?.timeZone ?? myTimeZone();
  const [f, setF] = useState(() => ({
    title: event?.title ?? '', description: event?.description ?? '', location: event?.location ?? '',
    start: toZonedInput(event?.start ?? (defaultStart ?? new Date()).toISOString(), tz), hours: String((event?.durationMinutes ?? 120) / 60),
    limit: event?.participantLimit ? String(event.participantLimit) : '', target: defaultChannelId ?? '',
  }));
  const [submitted, setSubmitted] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const target = f.target || calendars[0]?.channel.id || `server:${servers[0]?.id ?? ''}`;
  const input: EventInput = {
    title: f.title, description: f.description, location: f.location, start: fromZonedInput(f.start, tz), durationMinutes: Math.round(Number(f.hours) * 60),
    timeZone: tz, recurrence: event?.recurrence ?? null, participantLimit: f.limit ? Number(f.limit) : null,
  };
  const errors = validateEventInput(input);
  const err = (k: keyof typeof errors) => (submitted && errors[k] ? <span role="alert" style={{ fontSize: 11.5, color: 'var(--mu-err)', fontWeight: 400 }}>{errors[k]}</span> : null);
  const done = async (msg: string) => { await qc.invalidateQueries({ queryKey: qk.events }); toast(msg); onDone(); };
  const save = async () => {
    setSubmitted(true);
    if (Object.keys(errors).length) return;
    try {
      if (event) { await services().calendar.updateEvent(event.id, input); await done('Event updated.'); }
      else { await services().calendar.createEvent(target.startsWith('server:') ? { serverId: target.slice(7) } : { channelId: target }, input); await done('Event created.'); }
    } catch (e) { setProblem(problemOf(e)); }
  };
  const label = { display: 'grid', gap: 4, fontSize: 12, fontWeight: 600 } as const;
  return (
    <form style={{ display: 'grid', gap: 10 }} noValidate onSubmit={(e) => { e.preventDefault(); void save(); }}>
      <Dialog.Title style={{ margin: 0, fontSize: 15 }}>{event ? 'Edit event' : 'New event'}</Dialog.Title>
      <label style={label}>Title<input className="mu-input" aria-invalid={submitted && !!errors.title} value={f.title} onChange={(e) => setF({ ...f, title: e.target.value })} />{err('title')}</label>
      {!event && <label style={label}>Calendar<select className="mu-input" value={target} onChange={(e) => setF({ ...f, target: e.target.value })}>
        {calendars.map((c) => <option key={c.channel.id} value={c.channel.id}>{c.channel.name} · {c.community.name}</option>)}
        {servers.map((s) => <option key={s.id} value={`server:${s.id}`}>Personal · {s.host}</option>)}
      </select></label>}
      <div style={{ display: 'grid', gridTemplateColumns: 'minmax(0, 2fr) minmax(0, 1fr)', gap: 8 }}>
        <label style={label}>Starts ({tz})<input className="mu-input" type="datetime-local" aria-invalid={submitted && !!errors.start} value={f.start} onChange={(e) => setF({ ...f, start: e.target.value })} />{err('start')}</label>
        <label style={label}>Hours<input className="mu-input" type="number" min={0.25} step={0.25} aria-invalid={submitted && !!errors.durationMinutes} value={f.hours} onChange={(e) => setF({ ...f, hours: e.target.value })} />{err('durationMinutes')}</label>
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: 'minmax(0, 2fr) minmax(0, 1fr)', gap: 8 }}>
        <label style={label}>Location or voice room<input className="mu-input" maxLength={200} value={f.location} onChange={(e) => setF({ ...f, location: e.target.value })} /></label>
        <label style={label}>Participant limit<input className="mu-input" type="number" min={1} placeholder="None" aria-invalid={submitted && !!errors.participantLimit} value={f.limit} onChange={(e) => setF({ ...f, limit: e.target.value })} />{err('participantLimit')}</label>
      </div>
      <label style={label}>Description<textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={3} maxLength={4000} value={f.description} onChange={(e) => setF({ ...f, description: e.target.value })} /></label>
      {problem && <p role="alert" style={{ margin: 0, color: 'var(--mu-err)' }}>{problem}</p>}
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        {event && <Button variant="danger" onClick={async () => { if (window.confirm(`Delete “${event.title}” and all its occurrences?`)) { try { await services().calendar.deleteEvent(event.id); await done('Event deleted.'); } catch (e) { setProblem(problemOf(e)); } } }}>Delete</Button>}
        <span style={{ flex: 1 }} />
        <Dialog.Close asChild><Button>Cancel</Button></Dialog.Close>
        <Button variant="primary" type="submit">{event ? 'Save changes' : 'Create event'}</Button>
      </div>
    </form>
  );
}
