import { useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { useQueryClient } from '@tanstack/react-query';
import type { CalendarEvent, CalendarEventInput, Recurrence } from '@/types/models';
import { services } from '@/services/container';
import { qk, useMe } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Button, Segmented } from '@/components/ui/primitives';
import { toLocalInput, validateEventInput } from './dates';

export const CALENDARS = ['Community', 'Star Citizen', 'Arma Reforger', 'Helldivers 2', 'Blockhaus', 'Personal'] as const;

/** Create (event undefined) or edit an event. Delete is offered when editing. */
export function EventEditorDialog({ open, onOpenChange, event, defaultStart }: { open: boolean; onOpenChange: (o: boolean) => void; event?: CalendarEvent; defaultStart?: Date }) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(520px, 94vw)', padding: 16, gap: 10 }} aria-describedby={undefined}>
          {open && <EventForm event={event} defaultStart={defaultStart} onDone={() => onOpenChange(false)} />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function EventForm({ event, defaultStart, onDone }: { event?: CalendarEvent; defaultStart?: Date; onDone: () => void }) {
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const me = useMe().data;
  const initialStart = event?.start ?? new Date(defaultStart ?? Date.now()).toISOString();
  const [f, setF] = useState({
    title: event?.title ?? '', description: event?.description ?? '', calendar: event?.calendar ?? 'Community', start: toLocalInput(initialStart),
    hours: String((event?.durationMinutes ?? 120) / 60), recurrence: (event?.recurrence ?? 'none') as Recurrence, location: event?.location ?? '', limit: event?.participantLimit ? String(event.participantLimit) : '',
  });
  const [submitted, setSubmitted] = useState(false);
  const input: CalendarEventInput = {
    title: f.title, description: f.description, calendar: f.calendar, communityId: f.calendar === 'Personal' ? null : event?.communityId ?? 'vgc',
    start: f.start ? new Date(f.start).toISOString() : '', durationMinutes: Math.round(Number(f.hours) * 60), recurrence: f.recurrence, location: f.location,
    hostId: event?.hostId ?? me?.id ?? '', participantLimit: f.limit ? Number(f.limit) : null,
  };
  const errors = validateEventInput(input);
  const err = (k: keyof typeof errors) => (submitted && errors[k] ? <span role="alert" style={{ fontSize: 11.5, color: 'var(--mu-err)', fontWeight: 400 }}>{errors[k]}</span> : null);
  const done = async (msg: string) => { await qc.invalidateQueries({ queryKey: qk.events }); toast(msg); onDone(); };
  const save = async () => {
    setSubmitted(true);
    if (Object.keys(errors).length) return;
    try {
      if (event) { await services().calendar.updateEvent(event.id, input); await done('Event updated. Attendees are notified.'); }
      else { await services().calendar.createEvent(input); await done('Event created.'); }
    } catch (e) { toast((e as Error).message); }
  };
  const label = { display: 'grid', gap: 4, fontSize: 12, fontWeight: 600 } as const;
  return (
    <form style={{ display: 'grid', gap: 10 }} noValidate onSubmit={(e) => { e.preventDefault(); void save(); }}>
      <Dialog.Title style={{ margin: 0, fontSize: 15 }}>{event ? 'Edit event' : 'New event'}</Dialog.Title>
      <label style={label}>Title<input className="mu-input" aria-invalid={submitted && !!errors.title} value={f.title} onChange={(e) => setF({ ...f, title: e.target.value })} />{err('title')}</label>
      <div style={{ display: 'grid', gridTemplateColumns: 'minmax(0, 2fr) minmax(0, 1fr)', gap: 8 }}>
        <label style={label}>Starts (your time)<input className="mu-input" type="datetime-local" aria-invalid={submitted && !!errors.start} value={f.start} onChange={(e) => setF({ ...f, start: e.target.value })} />{err('start')}</label>
        <label style={label}>Hours<input className="mu-input" type="number" min={0.25} step={0.25} aria-invalid={submitted && !!errors.durationMinutes} value={f.hours} onChange={(e) => setF({ ...f, hours: e.target.value })} />{err('durationMinutes')}</label>
      </div>
      <label style={label}>Calendar<select className="mu-input" value={f.calendar} onChange={(e) => setF({ ...f, calendar: e.target.value })}>{CALENDARS.map((c) => <option key={c}>{c}</option>)}</select></label>
      <div style={label}>Repeats<Segmented label="Repeats" value={f.recurrence} onChange={(recurrence) => setF({ ...f, recurrence })} options={[{ value: 'none', label: 'Never' }, { value: 'weekly', label: 'Weekly' }, { value: 'monthly', label: 'Monthly' }]} /></div>
      <div style={{ display: 'grid', gridTemplateColumns: 'minmax(0, 2fr) minmax(0, 1fr)', gap: 8 }}>
        <label style={label}>Location or voice room<input className="mu-input" value={f.location} onChange={(e) => setF({ ...f, location: e.target.value })} /></label>
        <label style={label}>Participant limit<input className="mu-input" type="number" min={1} placeholder="None" aria-invalid={submitted && !!errors.participantLimit} value={f.limit} onChange={(e) => setF({ ...f, limit: e.target.value })} />{err('participantLimit')}</label>
      </div>
      <label style={label}>Description<textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={3} value={f.description} onChange={(e) => setF({ ...f, description: e.target.value })} /></label>
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        {event && <Button variant="danger" onClick={async () => { if (window.confirm(`Delete “${event.title}”? Attendees are notified.`)) { await services().calendar.deleteEvent(event.id); await done('Event deleted.'); } }}>Delete</Button>}
        <span style={{ flex: 1 }} />
        <Dialog.Close asChild><Button>Cancel</Button></Dialog.Close>
        <Button variant="primary" type="submit">{event ? 'Save changes' : 'Create event'}</Button>
      </div>
    </form>
  );
}
