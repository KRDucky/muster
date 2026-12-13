import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CalendarEvent } from '@/types/models';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const ME = `${A}|u1`;
const BOB = `${A}|u2`;
const CAROL = `${A}|u3`;
const occ = (extra: Partial<CalendarEvent> = {}): CalendarEvent => ({
  id: `${A}|e1`, channelId: `${A}|cal1`, communityId: `${A}|k1`, hostId: BOB, title: 'Op Anvil', description: '', location: 'Net',
  start: '2030-01-04T19:00:00Z', durationMinutes: 120, timeZone: 'UTC', recurrence: { frequency: 'weekly', interval: 1, until: null, count: null }, participantLimit: 2,
  occurrenceStart: '2030-01-11T19:00:00Z', occurrenceEnd: '2030-01-11T21:00:00Z', goingCount: 2, maybeCount: 0, waitlistCount: 0, myRsvp: null, myWaitlistPosition: null, ...extra,
});
const download = vi.fn();
vi.mock('@/lib/download', () => ({ downloadText: (...a: unknown[]) => download(...a) }));
const calendar = {
  listEvents: vi.fn(async (): Promise<CalendarEvent[]> => [occ()]),
  setRsvp: vi.fn(async () => ({ myRsvp: 'waitlisted' as const, myWaitlistPosition: 1 })),
  listRsvps: vi.fn(async () => ({ going: [BOB, CAROL], waitlist: [], maybe: [], declined: [] })),
  listAttendance: vi.fn(async (): Promise<string[]> => []),
  setAttendance: vi.fn(async () => undefined),
  exportIcs: vi.fn(async () => 'BEGIN:VCALENDAR'),
  updateEvent: vi.fn(async () => undefined),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    calendar,
    identity: { me: async () => ({ id: ME }), getUsers: async () => [{ id: BOB, displayName: 'Bob' }, { id: CAROL, displayName: 'Carol' }, { id: ME, displayName: 'Alice' }] },
    communities: { listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: 'Member' }], getChannels: async () => [] },
    servers: { list: async () => [], state: () => 'authenticated' },
  }),
}));
const { EventDetailsPanel } = await import('./CalendarPanels');
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><EventDetailsPanel /></Tooltip.Provider></QueryClientProvider>);
const select = (occurrence = '2030-01-11T19:00:00Z') => useUi.setState({ selectedOccurrence: { eventId: `${A}|e1`, occurrence } });

beforeEach(() => { vi.clearAllMocks(); calendar.listEvents.mockResolvedValue([occ()]); select(); });

describe('event details', () => {
  it('answers the selected occurrence, joining the waitlist when it is full', async () => {
    calendar.listEvents.mockResolvedValue([occ({ occurrenceStart: '2030-01-04T19:00:00Z' }), occ()]);
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Join waitlist' }));
    await waitFor(() => expect(calendar.setRsvp).toHaveBeenCalledWith(`${A}|e1`, '2030-01-11T19:00:00Z', 'going'));
  });

  it('shows my place on the waitlist and lets me withdraw', async () => {
    calendar.listEvents.mockResolvedValue([occ({ myRsvp: 'waitlisted', myWaitlistPosition: 2, waitlistCount: 2 })]);
    show();
    expect(await screen.findByText(/Waitlisted — place 2/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Withdraw answer' }));
    await waitFor(() => expect(calendar.setRsvp).toHaveBeenCalledWith(`${A}|e1`, '2030-01-11T19:00:00Z', null));
  });

  it("lists who is going by name", async () => {
    show();
    const going = await screen.findByRole('list', { name: 'Going' });
    expect(await within(going).findByText('Carol')).toBeTruthy();
    expect(calendar.listRsvps).toHaveBeenCalledWith(`${A}|e1`, '2030-01-11T19:00:00Z');
  });

  it('lets the host mark who attended once the occurrence has started', async () => {
    calendar.listEvents.mockResolvedValue([occ({ hostId: ME, occurrenceStart: '2026-01-02T19:00:00Z', occurrenceEnd: '2026-01-02T21:00:00Z' })]);
    select('2026-01-02T19:00:00Z');
    show();
    fireEvent.click(await screen.findByRole('checkbox', { name: 'Carol attended' }));
    await waitFor(() => expect(calendar.setAttendance).toHaveBeenCalledWith(`${A}|e1`, '2026-01-02T19:00:00Z', CAROL, true));
  });

  it('offers no attendance before it starts or to others, and no answers on personal events', async () => {
    calendar.listEvents.mockResolvedValue([occ({ channelId: null, communityId: null, hostId: ME })]);
    show();
    await screen.findByText('Op Anvil');
    expect(screen.queryByRole('group', { name: 'RSVP' })).toBeNull();
    expect(screen.queryByRole('checkbox')).toBeNull();
  });

  it('exports the event to a calendar app', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Export to calendar app' }));
    await waitFor(() => expect(download).toHaveBeenCalledWith('op-anvil.ics', 'BEGIN:VCALENDAR', 'text/calendar'));
    expect(calendar.exportIcs).toHaveBeenCalledWith([`${A}|e1`]);
  });

  it("refreshes each minute, so others' answers show without reopening", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      show();
      await screen.findByText('Op Anvil');
      const events = calendar.listEvents.mock.calls.length;
      const answers = calendar.listRsvps.mock.calls.length;
      await vi.advanceTimersByTimeAsync(61_000);
      expect(calendar.listEvents.mock.calls.length).toBeGreaterThan(events);
      expect(calendar.listRsvps.mock.calls.length).toBeGreaterThan(answers);
    } finally { vi.useRealTimers(); }
  });

  it('keeps showing the event after I move its start', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit event' }));
    calendar.listEvents.mockResolvedValue([occ({ start: '2030-01-04T20:00:00Z', occurrenceStart: '2030-01-11T20:00:00Z', occurrenceEnd: '2030-01-11T22:00:00Z' })]);
    fireEvent.change(await screen.findByLabelText(/^Starts/), { target: { value: '2030-01-04T20:00' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(calendar.updateEvent).toHaveBeenCalledWith(`${A}|e1`, { start: '2030-01-04T20:00:00.000Z' }));
    await waitFor(() => expect(screen.queryByText('Event not found')).toBeNull());
    expect(await screen.findByRole('heading', { name: /Op Anvil/ })).toBeTruthy();
    expect(useUi.getState().selectedOccurrence?.occurrence).toBe('2030-01-11T20:00:00Z');
  });

  it('starts fresh when another occurrence is selected: no open editor, no old problem', async () => {
    calendar.listEvents.mockResolvedValue([occ(), occ({ occurrenceStart: '2030-01-18T19:00:00Z', occurrenceEnd: '2030-01-18T21:00:00Z' })]);
    calendar.setRsvp.mockRejectedValueOnce(new Error('This event is full'));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Join waitlist' }));
    expect(await screen.findByText('This event is full')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Edit event' }));
    expect(await screen.findByRole('dialog')).toBeTruthy();
    act(() => select('2030-01-18T19:00:00Z'));
    // Once the new occurrence is on screen (not while it loads).
    expect(await screen.findByText(new RegExp(new Date('2030-01-18T19:00:00Z').toLocaleString([], { dateStyle: 'full', timeStyle: 'short' })))).toBeTruthy();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.queryByText('This event is full')).toBeNull();
  });

  it('offers no answers once the occurrence has ended', async () => {
    calendar.listEvents.mockResolvedValue([occ({ occurrenceStart: '2026-01-02T19:00:00Z', occurrenceEnd: '2026-01-02T21:00:00Z' })]);
    select('2026-01-02T19:00:00Z');
    show();
    expect(await screen.findByText('Ended')).toBeTruthy();
    expect(screen.queryByRole('button', { name: /Going|Join waitlist/ })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Maybe' })).toBeNull();
  });

  it('shows my answer as soon as the server takes it', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Join waitlist' }));
    // The refresh after it has not come back yet.
    calendar.listEvents.mockImplementation(() => new Promise(() => undefined));
    expect(await screen.findByText(/Waitlisted — place 1/)).toBeTruthy();
  });
});

describe('event details with nothing picked', () => {
  it('event details shows the next event when none is picked', async () => {
    useUi.setState({ selectedOccurrence: null });
    show();
    expect(await screen.findByText('Next up')).toBeTruthy();
    expect(await screen.findByRole('heading', { name: /Op Anvil/ })).toBeTruthy();
  });

  it('says there is nothing coming up when there is no next event', async () => {
    useUi.setState({ selectedOccurrence: null });
    calendar.listEvents.mockResolvedValue([]);
    show();
    expect(await screen.findByText('No upcoming events')).toBeTruthy();
  });
});

describe('event details when the next event cannot be looked up', () => {
  it('says the lookup failed instead of claiming nothing is coming up', async () => {
    useUi.setState({ selectedOccurrence: null });
    calendar.listEvents.mockRejectedValue(new Error('down'));
    show();
    expect(await screen.findByText("Couldn't load upcoming events")).toBeTruthy();
    expect(screen.queryByText('No upcoming events')).toBeNull();
  });
});
