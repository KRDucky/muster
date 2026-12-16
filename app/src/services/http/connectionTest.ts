import type { ConnectionTest } from '../types';
import type { ServerApi } from './serverAccess';

const PATH = '/voice/bandwidth-test';
const CHUNK = 64 * 1024;
/** Stop after this long or this many chunks, whichever comes first, so a slow link isn't tied up. */
const DURATION_MS = 5000;
const MAX_CHUNKS = 64;

interface Received { bytes: number; micros: number }

/**
 * Measures the connection to one server, the way OBS's auto-configuration does before it picks
 * a bitrate: three pings for the round trip (the median), then 64 KiB uploads one after another.
 * The upload rate is what the server received over the time it spent receiving it.
 */
export async function measureConnection(api: ServerApi, origin: string, now: () => number = () => performance.now()): Promise<ConnectionTest> {
  const rtts: number[] = [];
  for (let i = 0; i < 3; i++) {
    const start = now();
    await api.call(origin, PATH);
    rtts.push(now() - start);
  }
  rtts.sort((a, b) => a - b);
  const chunk = new Blob([new Uint8Array(CHUNK)], { type: 'application/octet-stream' });
  let bytes = 0;
  let micros = 0;
  const start = now();
  for (let sent = 0; sent < MAX_CHUNKS && now() - start < DURATION_MS; sent++) {
    const received = await api.call<Received>(origin, PATH, { method: 'POST', raw: chunk });
    bytes += received.bytes;
    micros += received.micros;
  }
  return {
    uploadKbps: (bytes * 8) / Math.max(micros, 1) * 1000,
    rttMs: rtts[1]!,
    testedAt: new Date().toISOString(),
  };
}
