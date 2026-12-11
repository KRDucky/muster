import { describe, expect, it, vi } from 'vitest';
import { isNotAvailable, notAvailable } from './notAvailable';
import { createHttpServices } from './createHttpServices';
import { ApiError } from './client';

describe('live mode without a wired adapter', () => {
  it('rejects every method instead of answering', async () => {
    const wrapped = notAvailable({ a: async () => 1, b: (_x: number) => Promise.resolve('two') });
    await expect(wrapped.a()).rejects.toMatchObject({ code: 'not_available' });
    await expect(wrapped.b(2)).rejects.toMatchObject({ code: 'not_available' });
  });

  it('never returns mock data from the HTTP services', async () => {
    const fetcher = vi.fn<typeof fetch>(async () => Response.json({}));
    const services = createHttpServices(fetcher);
    await expect(services.calendar.listEvents({ from: '2026-01-01', to: '2026-02-01' })).rejects.toMatchObject({ code: 'not_available' });
    await expect(services.steam.state()).rejects.toMatchObject({ code: 'not_available' });
    // Already-live services are untouched.
    await expect(services.discovery.listIndexers()).resolves.toEqual([]);
  });

  it('tells the not-available error apart from others', () => {
    expect(isNotAvailable(new ApiError('not_available', 'x'))).toBe(true);
    expect(isNotAvailable(new ApiError('network', 'x'))).toBe(false);
    expect(isNotAvailable(new Error('x'))).toBe(false);
  });
});
