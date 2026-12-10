import type { DirectoryListing, DirectoryQuery, Indexer } from '../types';
import type { RegistrationPolicy } from '@/types/capabilities';
import { ApiError, createHttpClient, normalizeServerOrigin } from './client';
import { memoryStore, type KeyValueStore } from './serverAccess';

/**
 * Discovery indexers (API.md "Discovery indexer"): optional directories anyone may run.
 *
 * - The person chooses which indexers to use; none is built in, so there is no central service.
 * - An indexer only says where a server is. Connecting goes to the server directly.
 * - Everything an indexer returns is the listed server's own claim, as untrusted text. The
 *   server's address is its identity and is always shown next to its name.
 * - One indexer failing never hides the others' results.
 */

const LIST_KEY = 'muster.indexers.v1';

interface StoredIndexer { origin: string; enabled: boolean }

/** One `GET /api/v1/directory/instances` item. */
interface DirectoryEntry {
  url: string; name: string; description: string; language: string | null; tags: string[];
  registration: RegistrationPolicy; memberCount: number | null; version: string;
  recruitingCommunities: number; games: string[];
}

const REGISTRATION = new Set<RegistrationPolicy>(['open', 'invite', 'application', 'closed']);
const isStrings = (v: unknown): v is string[] => Array.isArray(v) && v.every((s) => typeof s === 'string');

/** Keeps entries with the shape the client relies on; anything else from an indexer is dropped. */
export function isDirectoryEntry(v: unknown): v is DirectoryEntry {
  if (typeof v !== 'object' || v === null) return false;
  const e = v as Record<string, unknown>;
  return typeof e.url === 'string' && typeof e.name === 'string' && typeof e.description === 'string'
    && (e.language === null || typeof e.language === 'string') && isStrings(e.tags) && isStrings(e.games)
    && REGISTRATION.has(e.registration as RegistrationPolicy) && (e.memberCount === null || typeof e.memberCount === 'number')
    && typeof e.version === 'string' && typeof e.recruitingCommunities === 'number';
}

const hostOf = (origin: string) => new URL(origin).host;

export function toListing(entry: DirectoryEntry, indexerOrigin: string): DirectoryListing | null {
  let origin: string;
  try { origin = normalizeServerOrigin(entry.url); } catch { return null; }
  return {
    id: `${indexerOrigin} ${origin}`, host: hostOf(origin), name: entry.name, description: entry.description,
    games: entry.games, tags: entry.tags, language: entry.language ?? '', region: '',
    recruiting: entry.recruitingCommunities > 0, registration: entry.registration, memberCount: entry.memberCount,
    // Listed entries were verified within the last three days; whether the server is up now is only known on connect.
    status: 'online', latencyMs: null,
    verifiedListing: true, indexer: hostOf(indexerOrigin), serverVersion: entry.version,
  };
}

export function createIndexerAccess(options: { fetcher?: typeof fetch; storage?: KeyValueStore } = {}) {
  const { fetcher, storage = memoryStore() } = options;
  const load = async () => (await storage.get<StoredIndexer[]>(LIST_KEY)) ?? [];
  const save = (list: StoredIndexer[]) => storage.set(LIST_KEY, list);
  const view = (s: StoredIndexer): Indexer => ({ id: s.origin, host: hostOf(s.origin), name: hostOf(s.origin), enabled: s.enabled });

  async function search(origin: string, q: DirectoryQuery): Promise<DirectoryListing[]> {
    const query = new URLSearchParams();
    if (q.text) query.set('q', q.text);
    if (q.language) query.set('language', q.language);
    if (q.registration) query.set('registration', q.registration);
    if (q.game) query.set('game', q.game);
    const page = await createHttpClient(origin, { fetcher }).page<unknown>('/directory/instances', { query, feature: 'directory', signal: AbortSignal.timeout(10_000) });
    return page.items.filter(isDirectoryEntry).map((e) => toListing(e, origin)).filter((l): l is DirectoryListing => l !== null);
  }

  return {
    async listIndexers() { return (await load()).map(view); },

    /** Checks that the address is a Muster indexer before remembering it. */
    async addIndexer(input: string): Promise<Indexer> {
      const origin = normalizeServerOrigin(input);
      const doc = await createHttpClient(origin, { fetcher }).capabilities().catch(() => {
        throw new ApiError('unreachable', `${hostOf(origin)} did not answer as a Muster indexer.`);
      });
      if (doc.software !== 'muster-indexer' || !doc.apiVersions.includes('v1') || !doc.features.includes('directory')) {
        throw new ApiError('not_an_indexer', `${hostOf(origin)} is not a Muster indexer.`);
      }
      const list = await load();
      const existing = list.find((s) => s.origin === origin);
      if (existing) return view(existing);
      const added = { origin, enabled: true };
      await save([...list, added]);
      return view(added);
    },

    async setIndexerEnabled(id: string, enabled: boolean) {
      await save((await load()).map((s) => (s.origin === id ? { ...s, enabled } : s)));
    },

    async removeIndexer(id: string) {
      await save((await load()).filter((s) => s.origin !== id));
    },

    /** Every enabled indexer, merged by server address (first indexer wins). Fails only when every indexer failed. */
    async search(q: DirectoryQuery): Promise<DirectoryListing[]> {
      const enabled = (await load()).filter((s) => s.enabled);
      const results = await Promise.allSettled(enabled.map((s) => search(s.origin, q)));
      if (enabled.length && results.every((r) => r.status === 'rejected')) {
        throw new ApiError('indexers_unavailable', 'None of your indexers answered. Try again, or connect by address.');
      }
      const seen = new Set<string>();
      const merged: DirectoryListing[] = [];
      for (const r of results) {
        if (r.status !== 'fulfilled') continue;
        for (const l of r.value) {
          if (seen.has(l.host) || (q.recruitingOnly && !l.recruiting)) continue;
          seen.add(l.host);
          merged.push(l);
        }
      }
      return merged;
    },
  };
}
