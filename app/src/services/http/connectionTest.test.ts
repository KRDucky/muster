import { describe, expect, it } from 'vitest';
import { ApiError } from './client';
import { measureConnection, MAX_CHUNKS, SERVER_UPLOADS_PER_MINUTE } from './connectionTest';
import { fakeApi } from './fakeApi.testutil';

const A = 'https://a.example';
const CHUNK = 256 * 1024;

/** Pings of 30, 10 and 20 ms (median 20); each upload takes `wallMs` and the server reports `micros`. */
function server(wallMs: number, micros: number, failAfter = Infinity) {
  let now = 0;
  let posts = 0;
  const pings = [30, 10, 20];
  const { api, calls } = fakeApi({ [A]: {
    'GET /voice/bandwidth-test': () => { now += pings.shift() ?? 0; return null; },
    'POST /voice/bandwidth-test': () => {
      if (++posts > failAfter) return new ApiError('rate_limited', 'Too many requests', 429);
      now += wallMs;
      return { bytes: CHUNK, micros };
    },
  } });
  return { api, calls, now: () => now };
}
const posts = <T extends { method: string }>(calls: T[]) => calls.filter((c) => c.method === 'POST');

describe('connection test', () => {
  it('times three pings and adds up what the server received', async () => {
    // 256 KiB in 50 ms by the server's clock; 60 ms wall, 40 ms of it past the round trip.
    const { api, calls, now } = server(60, 50000);
    const result = await measureConnection(api, A, now);
    expect(result.rttMs).toBe(20);
    expect(posts(calls)[0]?.settings.raw?.size).toBe(CHUNK);
    // The slower of the two: 262144 × 8 / 50 ms = 41943.04 kbps (the app's own clock says 52428.8).
    expect(result.uploadKbps).toBeCloseTo(41943.04, 1);
    expect(typeof result.testedAt).toBe('string');
  });

  it('fits two whole tests in the server limit, so a retry within the minute works', async () => {
    expect(MAX_CHUNKS * 2).toBeLessThanOrEqual(SERVER_UPLOADS_PER_MINUTE);
    const { api, calls, now } = server(60, 50000);
    await measureConnection(api, A, now);
    expect(posts(calls)).toHaveLength(MAX_CHUNKS);
  });

  it('stops once 5 s have passed on a slow link', async () => {
    const { api, calls, now } = server(1000, 990000);
    await measureConnection(api, A, now);
    expect(posts(calls)).toHaveLength(5);
  });

  it("uses the app's own timing when a buffering proxy hides the server's", async () => {
    // nginx hands the whole body over at once: the server saw it in 0.1 ms.
    const { api, now } = server(60, 100);
    const result = await measureConnection(api, A, now);
    // 262144 × 8 / (60 − 20) ms = 52428.8 kbps, not gigabits.
    expect(result.uploadKbps).toBeCloseTo(52428.8, 1);
  });

  it('keeps what it measured when the server refuses partway', async () => {
    const { api, now } = server(60, 50000, 3);
    const result = await measureConnection(api, A, now);
    expect(result.uploadKbps).toBeCloseTo(41943.04, 1);
  });

  it('fails when no upload got through', async () => {
    const { api, now } = server(60, 50000, 0);
    await expect(measureConnection(api, A, now)).rejects.toMatchObject({ code: 'rate_limited' });
  });
});
