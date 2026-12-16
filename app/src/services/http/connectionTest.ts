import type { ConnectionTest } from '../types';
import type { ServerApi } from './serverAccess';

const PATH = '/voice/bandwidth-test';
/** The most the server takes in one upload. */
const CHUNK = 256 * 1024;
/** The server allows this many uploads per account per minute (`voice::bandwidth::UPLOADS`). */
export const SERVER_UPLOADS_PER_MINUTE = 40;
/** Stop after this long or this many chunks, whichever comes first: a slow link isn't tied up, and two whole tests fit in the server's limit. */
const DURATION_MS = 5000;
export const MAX_CHUNKS = 16;

interface Received { bytes: number; micros: number }

/**
 * Measures the connection to one server, the way OBS's auto-configuration does before it picks
 * a bitrate: three pings for the round trip (the median), then 256 KiB uploads one after another.
 *
 * The upload rate is the slower of two clocks: the server's (from the first byte it received to
 * the last) and the app's (each upload's time less a round trip). A proxy that buffers the body,
 * like nginx by default, hands it over at once and makes the server's clock read near zero.
 * A refusal partway (the rate limit) keeps what was measured; with nothing measured, it fails.
 */
export async function measureConnection(api: ServerApi, origin: string, now: () => number = () => performance.now()): Promise<ConnectionTest> {
  const rtts: number[] = [];
  for (let i = 0; i < 3; i++) {
    const start = now();
    await api.call(origin, PATH);
    rtts.push(now() - start);
  }
  rtts.sort((a, b) => a - b);
  const rttMs = rtts[1] ?? 0;
  const chunk = new Blob([new Uint8Array(CHUNK)], { type: 'application/octet-stream' });
  let bytes = 0;
  let serverMicros = 0;
  let appMs = 0;
  const start = now();
  for (let sent = 0; sent < MAX_CHUNKS && now() - start < DURATION_MS; sent++) {
    const before = now();
    let received: Received;
    try {
      received = await api.call<Received>(origin, PATH, { method: 'POST', raw: chunk });
    } catch (e) {
      if (bytes === 0) throw e;
      break;
    }
    bytes += received.bytes;
    serverMicros += received.micros;
    appMs += Math.max(now() - before - rttMs, 1);
  }
  const bits = bytes * 8;
  const byServer = bits / Math.max(serverMicros, 1) * 1000;
  const byApp = bits / appMs;
  return { uploadKbps: Math.min(byServer, byApp), rttMs, testedAt: new Date().toISOString() };
}
