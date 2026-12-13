import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CalendarEvent, Channel } from '@/types/models';
import { useLeftOut } from '@/stores/leftOutStore';

const A = 'https://a.example';
const B = 'https://b.example';
const occ = (extra: Partial<CalendarEvent> = {}): CalendarEvent => ({
  id: `${A}|e1`, channelId: `${A}|cal1`, communityId: `${A}|k1`, hostId: `${A}|u1`, title: 'Night op', description: '', location: '',
  start: '2026-11-07T00:30:00Z', durationMinutes: 60, timeZone: 'America/Chicago', recurrence: null, participantLimit: null,
  occurrenceStart: '2026-11-07T00:30:00Z', occurrenceEnd: '2026-11-07T01:30:00Z', goingCount: 0, maybeCount: 0, waitlistCount: 0, myRsvp: null, myWaitlistPosition: null, ...extra,
});
const calendar = {
  listEvents: vi.fn(async (_range: { from: string; to: string }, _channelId?: string): Promise<CalendarEvent[]> => [occ()]),
  exportIcs: vi.fn(async (_ids: string[]) => 'BEGIN:VCALENDAR'),
};
const download = vi.fn();
vi.mock('@/lib/download', () => ({ downloadText: (...a: unknown[]) => download(...a) }));
vi.mock('@/services/container', () => ({
  services: () => ({
    calendar,
    communities: {
      listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: 'Member' }],
      getChannels: async () => [{ id: `${A}|cal1`, name: 'ops', type: 'calendar', communityId: `${A}|k1`, archived: false }, { id: `${A}|cal2`, name: 'social', type: 'calendar', communityId: `${A}|k1`, archived: false }],
    },
    servers: { list: async () => [], connect: async () => undefined, state: () => 'authenticated' },
    identity: { me: async () => ({ id: `${A}|u1` }) },
  }),
}));
const { CalendarPanel } = await import('./CalendarPanels');
const show = (channel?: Channel) => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider>
    <CalendarPanel {...({ params: {}, api: { updateParameters: vi.fn() } } as unknown as Parameters<typeof CalendarPanel>[0])} channel={channel} />
  </Tooltip.Provider></QueryClientProvider>);

beforeEach(() => { vi.useFakeTimers({ toFake: ['Date'] }); vi.setSystemTime(new Date(2026, 10, 15, 12)); vi.clearAllMocks(); calendar.listEvents.mockResolvedValue([occ()]); useLeftOut.setState({ byList: {} }); });
afterEach(() => { vi.useRealTimers(); });

describe('calendar views', () => {
  it('the calendar module scopes to params.channelId', async () => {
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider>
      <CalendarPanel {...({ params: { channelId: `${A}|cal1` }, api: { updateParameters: vi.fn() } } as unknown as Parameters<typeof CalendarPanel>[0])} />
    </Tooltip.Provider></QueryClientProvider>);
    await waitFor(() => expect(calendar.listEvents).toHaveBeenCalled());
    expect(calendar.listEvents.mock.calls.every(([, id]) => id === `${A}|cal1`)).toBe(true);
    expect(screen.queryByRole('button', { name: /social · Wing/ })).toBeNull();
  });

  it('a calendar card pointed at one calendar offers the way back to all of them', async () => {
    const updateParameters = vi.fn();
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider>
      <CalendarPanel {...({ params: { channelId: `${A}|cal1` }, api: { updateParameters } } as unknown as Parameters<typeof CalendarPanel>[0])} />
    </Tooltip.Provider></QueryClientProvider>);
    fireEvent.click(await screen.findByRole('button', { name: 'All calendars' }));
    expect(updateParameters).toHaveBeenCalledWith({ channelId: undefined });
  });

  it("a calendar channel's own view has no all-calendars button", async () => {
    show({ id: `${A}|cal1`, name: 'social', type: 'calendar', communityId: `${A}|k1` } as Channel);
    await waitFor(() => expect(calendar.listEvents).toHaveBeenCalled());
    expect(screen.queryByRole('button', { name: 'All calendars' })).toBeNull();
  });

  it("asks every server for the month grid's range, at most 100 days", async () => {
    show();
    await waitFor(() => expect(calendar.listEvents).toHaveBeenCalled());
    const [range, channelId] = calendar.listEvents.mock.calls[0]!;
    expect(channelId).toBeUndefined();
    expect(Date.parse(range.from)).toBeLessThanOrEqual(new Date(2026, 9, 26).getTime());
    expect(Date.parse(range.to)).toBeGreaterThanOrEqual(new Date(2026, 11, 7).getTime());
    expect((Date.parse(range.to) - Date.parse(range.from)) / 864e5).toBeLessThanOrEqual(100);
  });

  it('puts an occurrence on its day in the chosen time zone', async () => {
    show();
    fireEvent.change(screen.getByLabelText('Time zone'), { target: { value: 'America/Chicago' } });
    const fri = await screen.findByLabelText(new Date(2026, 10, 6).toDateString());
    expect(await within(fri).findByRole('button', { name: /Night op/ })).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Time zone'), { target: { value: 'UTC' } });
    expect(within(screen.getByLabelText(new Date(2026, 10, 7).toDateString())).getByRole('button', { name: /Night op/ })).toBeTruthy();
  });

  it('filters by calendar with a chip per calendar channel and Personal', async () => {
    calendar.listEvents.mockResolvedValue([occ(), occ({ id: `${A}|e2`, title: 'Dentist', channelId: null, communityId: null })]);
    show();
    await screen.findByRole('button', { name: /Dentist/ });
    expect(screen.getByRole('button', { name: /social · Wing/ })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /^Personal$/ }));
    expect(screen.queryByRole('button', { name: /Dentist/ })).toBeNull();
    expect(screen.getByRole('button', { name: /Night op/ })).toBeTruthy();
  });

  it("asks only a calendar channel's own events in that channel", async () => {
    show({ id: `${A}|cal1`, name: 'ops', type: 'calendar', communityId: `${A}|k1` } as Channel);
    await waitFor(() => expect(calendar.listEvents).toHaveBeenCalled());
    expect(calendar.listEvents.mock.calls[0]?.[1]).toBe(`${A}|cal1`);
    expect(screen.queryByRole('button', { name: /^Personal$/ })).toBeNull();
  });

  it('names a server that did not answer', async () => {
    calendar.listEvents.mockImplementation(async () => { useLeftOut.getState().set('events', [B]); return [occ()]; });
    show();
    expect((await screen.findByRole('status')).textContent).toContain("b.example didn't answer");
  });

  it('creates from a time slot at that hour in the time zone the calendar is shown in', async () => {
    show();
    fireEvent.click(screen.getByRole('button', { name: 'Week' }));
    fireEvent.change(screen.getByLabelText('Time zone'), { target: { value: 'America/Chicago' } });
    fireEvent.click(await screen.findByRole('button', { name: 'Create event on 2026-11-15 at 19:00' }));
    expect(((await screen.findByLabelText('Starts (America/Chicago)')) as HTMLInputElement).value).toBe('2026-11-15T19:00');
  });

  it('steps from the last day of a month to the next month', async () => {
    vi.setSystemTime(new Date(2027, 0, 31, 12));
    show();
    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    expect(await screen.findByText('February 2027')).toBeTruthy();
  });
});

describe('calendar export', () => {
  it('says when a server had more events in view than one export takes', async () => {
    calendar.listEvents.mockResolvedValue(Array.from({ length: 101 }, (_, i) => occ({ id: `${A}|e${i}` })));
    show();
    await screen.findAllByText(/Night op/);
    fireEvent.click(screen.getByRole('button', { name: 'Export iCalendar (.ics)' }));
    await waitFor(() => expect(calendar.exportIcs).toHaveBeenCalled());
    expect((calendar.exportIcs.mock.calls[0] as unknown as [string[]])[0]).toHaveLength(100);
    expect((await screen.findByRole('alert')).textContent).toContain('first 100 of 101 events from a.example');
  });

  it('exports events whose ids name no server (mock mode)', async () => {
    calendar.listEvents.mockResolvedValue([occ({ id: 'e1' })]);
    show();
    await screen.findAllByText(/Night op/);
    fireEvent.click(screen.getByRole('button', { name: 'Export iCalendar (.ics)' }));
    await waitFor(() => expect(download).toHaveBeenCalledWith('muster-events.ics', 'BEGIN:VCALENDAR', 'text/calendar'));
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
