import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Availability, Channel } from '@/types/models';
import { myTimeZone, toZonedInput } from './dates';

const A = 'https://a.example';
const HOT = new Date(2026, 10, 18, 20).toISOString(); // Wednesday 20:00 local
const MINE = new Date(2026, 10, 19, 21).toISOString(); // Thursday 21:00 local
const calendar = {
  getAvailability: vi.fn(async (_c: string, _from: string, _to: string): Promise<Availability> => ({ memberCount: 12, slots: [{ hour: HOT, availableCount: 9, mine: false }, { hour: MINE, availableCount: 4, mine: true }] })),
  setAvailability: vi.fn(async () => undefined),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    calendar,
    communities: {
      listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: 'Member' }],
      getChannels: async () => [{ id: `${A}|s1`, name: 'op-planning', type: 'scheduling', communityId: `${A}|k1`, archived: false }, { id: `${A}|cal1`, name: 'ops', type: 'calendar', communityId: `${A}|k1`, archived: false }],
    },
    servers: { list: async () => [], state: () => 'authenticated' },
  }),
}));
const { AvailabilityPanel } = await import('./CalendarPanels');
const channel = { id: `${A}|s1`, name: 'op-planning', type: 'scheduling', communityId: `${A}|k1` } as Channel;
const show = (c?: Channel) => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><AvailabilityPanel channel={c} /></Tooltip.Provider></QueryClientProvider>);
const cell = (iso: string) => screen.findByRole('button', { name: new RegExp(`^${new Date(iso).toLocaleDateString([], { weekday: 'short', day: 'numeric' })} ${String(new Date(iso).getHours()).padStart(2, '0')}:00,`) });

beforeEach(() => { vi.useFakeTimers({ toFake: ['Date'] }); vi.setSystemTime(new Date(2026, 10, 18, 12)); vi.clearAllMocks(); });
afterEach(() => { vi.useRealTimers(); });

describe('availability', () => {
  it('asks for the week from Monday 00:00 my time', async () => {
    show(channel);
    await waitFor(() => expect(calendar.getAvailability).toHaveBeenCalled());
    expect(calendar.getAvailability.mock.calls[0]).toEqual([channel.id, new Date(2026, 10, 16).toISOString(), new Date(2026, 10, 23).toISOString()]);
    fireEvent.click(screen.getByRole('button', { name: 'Next week' }));
    await waitFor(() => expect(calendar.getAvailability).toHaveBeenLastCalledWith(channel.id, new Date(2026, 10, 23).toISOString(), new Date(2026, 10, 30).toISOString()));
  });

  it('shows each UTC hour at its local time with how many of the members are free', async () => {
    show(channel);
    const hot = await cell(HOT);
    expect(hot.getAttribute('aria-label')).toContain('9 of 12 free');
    expect(hot.getAttribute('aria-pressed')).toBe('false');
    expect((await cell(MINE)).getAttribute('aria-label')).toContain('including you');
  });

  it('marks and unmarks my hours', async () => {
    show(channel);
    fireEvent.click(await cell(MINE));
    await waitFor(() => expect(calendar.setAvailability).toHaveBeenCalledWith(channel.id, [MINE], false));
    fireEvent.click(await cell(HOT));
    await waitFor(() => expect(calendar.setAvailability).toHaveBeenCalledWith(channel.id, [HOT], true));
  });

  it('suggests the best hours and schedules an event at one', async () => {
    show(channel);
    const best = await screen.findByRole('list', { name: 'Suggested times' });
    const first = within(best).getAllByRole('listitem')[0]!;
    expect(first.textContent).toContain('9 of 12 free');
    fireEvent.click(within(first).getByRole('button', { name: 'Schedule' }));
    expect(((await screen.findByLabelText(/^Starts/)) as HTMLInputElement).value).toBe(toZonedInput(HOT, myTimeZone()));
  });

  it('offers my scheduling channels when opened without one', async () => {
    show();
    const pick = await screen.findByLabelText('Scheduling channel');
    await screen.findByRole('option', { name: 'op-planning · Wing' });
    fireEvent.change(pick, { target: { value: channel.id } });
    await waitFor(() => expect(calendar.getAvailability).toHaveBeenCalledWith(channel.id, expect.any(String), expect.any(String)));
  });
});
