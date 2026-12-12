import { render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { describe, expect, it, vi } from 'vitest';

const listEvents = vi.fn(async (_range: { from: string; to: string }) => [{
  id: 'https://a.example|e1', channelId: null, communityId: null, hostId: null, title: 'Dentist', description: '', location: '', start: '2030-01-01T09:00:00Z',
  durationMinutes: 30, timeZone: 'UTC', recurrence: null, participantLimit: null, occurrenceStart: '2030-01-01T09:00:00Z', occurrenceEnd: '2030-01-01T09:30:00Z',
  goingCount: 0, maybeCount: 0, waitlistCount: 0, myRsvp: null, myWaitlistPosition: null,
}]);
vi.mock('@/services/container', () => ({ services: () => ({ calendar: { listEvents }, communities: { listMyCommunities: async () => [] } }) }));
const { UpcomingEventsPanel } = await import('./OverviewPanels');

describe('upcoming events', () => {
  it('lists occurrences of the next two weeks, personal ones included', async () => {
    render(<QueryClientProvider client={new QueryClient()}><Tooltip.Provider><UpcomingEventsPanel /></Tooltip.Provider></QueryClientProvider>);
    expect(await screen.findByText('Dentist')).toBeTruthy();
    await waitFor(() => expect(listEvents).toHaveBeenCalled());
    const range = listEvents.mock.calls[0]![0];
    expect(Math.round((Date.parse(range.to) - Date.parse(range.from)) / 864e5)).toBe(14);
  });
});
