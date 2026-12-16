import { describe, expect, it } from 'vitest';
import { measureConnection } from './connectionTest';
import { fakeApi } from './fakeApi.testutil';

const A = 'https://a.example';

describe('connection test', () => {
  it('times three pings and adds up what the server received', async () => {
    let now = 0;
    const pings = [30, 10, 20];
    const { api, calls } = fakeApi({ [A]: {
      'GET /voice/bandwidth-test': () => { now += pings.shift() ?? 0; return null; },
      // Each chunk: 64 KiB received in 50 ms, and 1 s of wall time.
      'POST /voice/bandwidth-test': () => { now += 1000; return { bytes: 65536, micros: 50000 }; },
    } });
    const result = await measureConnection(api, A, () => now);
    expect(result.rttMs).toBe(20);
    const posts = calls.filter((c) => c.method === 'POST');
    // Stops once 5 s have passed, not after a fixed amount of data.
    expect(posts).toHaveLength(5);
    expect(posts[0]?.settings.raw?.size).toBe(65536);
    // 65536 bytes × 8 / 50 ms = 10485.76 kbps.
    expect(result.uploadKbps).toBeCloseTo(10485.76, 1);
    expect(typeof result.testedAt).toBe('string');
  });

  it('stops after 64 chunks on a fast link', async () => {
    const { api, calls } = fakeApi({ [A]: {
      'GET /voice/bandwidth-test': null,
      'POST /voice/bandwidth-test': { bytes: 65536, micros: 1000 },
    } });
    await measureConnection(api, A, () => 0);
    expect(calls.filter((c) => c.method === 'POST')).toHaveLength(64);
  });
});
