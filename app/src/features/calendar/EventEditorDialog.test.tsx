import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CalendarEvent } from '@/types/models';
import { ApiError } from '@/services/http/client';

const A = 'https://a.example';
const B = 'https://b.example';
const calendar = { createEvent: vi.fn(async () => undefined), updateEvent: vi.fn(async () => undefined), deleteEvent: vi.fn(async () => undefined) };
vi.mock('@/services/container', () => ({
  services: () => ({
    calendar,
    communities: {
      listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: 'Owner' }],
      getChannels: async () => [{ id: `${A}|cal1`, name: 'ops', type: 'calendar', communityId: `${A}|k1`, archived: false }],
    },
    servers: { list: async () => [{ id: A, host: 'a.example' }, { id: B, host: 'b.example' }], state: () => 'authenticated' },
  }),
}));
const { EventEditorDialog } = await import('./EventEditorDialog');
const series = (extra: Partial<CalendarEvent> = {}): CalendarEvent => ({
  id: `${A}|e1`, channelId: `${A}|cal1`, communityId: `${A}|k1`, hostId: `${A}|u1`, title: 'CQB', description: '', location: 'Net',
  start: '2026-10-24T00:00:00Z', durationMinutes: 120, timeZone: 'America/Chicago', recurrence: { frequency: 'weekly', interval: 1, until: null, count: null }, participantLimit: 16,
  occurrenceStart: '2026-11-07T01:00:00Z', occurrenceEnd: '2026-11-07T03:00:00Z', goingCount: 0, maybeCount: 0, waitlistCount: 0, myRsvp: null, myWaitlistPosition: null, ...extra,
});
const show = (props: Partial<Parameters<typeof EventEditorDialog>[0]> = {}) => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider>
    <EventEditorDialog open onOpenChange={() => {}} {...props} />
  </Tooltip.Provider></QueryClientProvider>);
const set = (label: string | RegExp, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });

beforeEach(() => { vi.clearAllMocks(); vi.spyOn(window, 'confirm').mockReturnValue(true); });

describe('event dialog', () => {
  it('creates a repeating event in a calendar channel at a wall-clock time in its time zone', async () => {
    show();
    await screen.findByRole('option', { name: 'ops · Wing' });
    set('Title', 'Op Anvil');
    set('Calendar', `${A}|cal1`);
    set('Event time zone', 'America/Chicago');
    set(/^Starts/, '2026-12-04T19:00');
    set('Hours', '2');
    set('Repeats', 'weekly');
    set('Every', '2');
    set('Ends', 'on');
    set('Last day', '2027-02-01');
    set('Participant limit', '12');
    fireEvent.click(screen.getByRole('button', { name: 'Create event' }));
    await waitFor(() => expect(calendar.createEvent).toHaveBeenCalledWith({ channelId: `${A}|cal1` }, {
      title: 'Op Anvil', description: '', location: '', start: '2026-12-05T01:00:00.000Z', durationMinutes: 120, timeZone: 'America/Chicago',
      recurrence: { frequency: 'weekly', interval: 2, until: '2027-02-02T05:59:00.000Z', count: null }, participantLimit: 12,
    }));
  });

  it('creates a personal event on the chosen server, ending after a number of times', async () => {
    show();
    await screen.findByRole('option', { name: 'Personal · b.example' });
    set('Title', 'Dentist');
    set('Calendar', `server:${B}`);
    set('Event time zone', 'UTC');
    set(/^Starts/, '2026-12-04T09:00');
    set('Repeats', 'monthly');
    set('Ends', 'after');
    set('Occurrences', '3');
    fireEvent.click(screen.getByRole('button', { name: 'Create event' }));
    await waitFor(() => expect(calendar.createEvent).toHaveBeenCalledWith({ serverId: B }, expect.objectContaining({
      start: '2026-12-04T09:00:00.000Z', timeZone: 'UTC', recurrence: { frequency: 'monthly', interval: 1, until: null, count: 3 },
    })));
  });

  it('edits only what changed, saying it changes every occurrence', async () => {
    show({ event: series() });
    expect(screen.getByText(/every occurrence/i)).toBeTruthy();
    expect((screen.getByLabelText(/^Starts/) as HTMLInputElement).value).toBe('2026-10-23T19:00');
    set('Title', 'CQB drills');
    set('Repeats', 'never');
    fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(calendar.updateEvent).toHaveBeenCalledWith(`${A}|e1`, { title: 'CQB drills', recurrence: null }));
  });

  it('deletes after asking', async () => {
    show({ event: series() });
    fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(calendar.deleteEvent).toHaveBeenCalledWith(`${A}|e1`));
  });

  it("shows the server's reason for a refusal", async () => {
    calendar.updateEvent.mockRejectedValueOnce(new ApiError('validation_failed', 'One or more fields are invalid', 400, { timeZone: 'Not a known time zone' }));
    show({ event: series() });
    set('Title', 'CQB drills');
    fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
    expect((await screen.findByRole('alert')).textContent).toContain('Not a known time zone');
  });

  it('leaves an end day and start it did not change alone, wherever they fall', async () => {
    show({ event: series({ start: '2026-10-24T00:00:30Z', recurrence: { frequency: 'weekly', interval: 1, until: '2026-12-20T18:00:00Z', count: null } }) });
    set('Title', 'CQB drills');
    fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(calendar.updateEvent).toHaveBeenCalledWith(`${A}|e1`, { title: 'CQB drills' }));
  });
});
