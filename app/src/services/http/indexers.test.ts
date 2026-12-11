import { describe, expect, it, vi } from 'vitest';
import { createIndexerAccess } from './indexers';
import { memoryStore } from './serverAccess';

const A = 'https://index-a.example';
const B = 'https://index-b.example';
const indexerCaps = { software: 'muster-indexer', version: '0.1.0', apiVersions: ['v1'], features: ['directory', 'directory.communities'], contact: null };

const entry = (url: string, extra: object = {}) => ({
  url, instanceId: 'i', name: `Name of ${url}`, description: '', language: 'en', tags: ['fps'], registration: 'open',
  memberCount: null, version: '0.1.0', firstSeenAt: '2026-12-03T05:40:00Z', verifiedAt: '2026-12-03T05:40:00Z',
  recruitingCommunities: 0, games: ['Arma 3'], ...extra,
});

/** Fake indexers by origin: capabilities and directory items, `pageSize` per page. `null` = unreachable. */
function network(indexers: Record<string, { caps?: unknown; items?: unknown[]; pageSize?: number; endless?: boolean; failAt?: string } | null>) {
  const requests: URL[] = [];
  const fetcher = vi.fn<typeof fetch>(async (input) => {
    const url = new URL(String(input));
    requests.push(url);
    const ix = indexers[url.origin];
    if (!ix) throw new TypeError('Failed to fetch');
    if (url.pathname === '/api/capabilities') return Response.json(ix.caps ?? indexerCaps);
    if (url.pathname === '/api/v1/directory/instances') {
      const items = ix.items ?? [];
      const size = ix.pageSize ?? items.length;
      if (ix.failAt !== undefined && url.searchParams.get('cursor') === ix.failAt) throw new TypeError('Failed to fetch');
      const from = Number(url.searchParams.get('cursor') ?? 0);
      const more = ix.endless || from + size < items.length;
      return Response.json({ items: items.slice(from, from + size), nextCursor: more ? String(from + size) : null });
    }
    return Response.json({ code: 'not_found', message: 'not found' }, { status: 404 });
  });
  return { fetcher, requests };
}

describe('indexers', () => {
  it('adds only real Muster indexers, and remembers them', async () => {
    const storage = memoryStore();
    const { fetcher } = network({ [A]: {}, [B]: { caps: { software: 'muster', version: '0.1.0', apiVersions: ['v1'], features: ['directory'] } } });
    const access = createIndexerAccess({ fetcher, storage });
    expect(await access.listIndexers()).toEqual([]); // none built in
    expect(await access.addIndexer('index-a.example')).toEqual({ id: A, host: 'index-a.example', name: 'index-a.example', enabled: true });
    await expect(access.addIndexer(B)).rejects.toMatchObject({ code: 'not_an_indexer' });
    await expect(access.addIndexer('https://down.example')).rejects.toMatchObject({ code: 'unreachable' });
    await expect(access.addIndexer('not a host/at all')).rejects.toMatchObject({ code: 'invalid_origin' });
    await access.addIndexer(A); // again: no duplicate
    expect((await createIndexerAccess({ fetcher, storage }).listIndexers()).map((i) => i.id)).toEqual([A]);
  });

  it('searches every enabled indexer with the filters, merging by server address', async () => {
    const { fetcher, requests } = network({
      [A]: { items: [entry('https://one.example'), entry('https://two.example:8443', { recruitingCommunities: 2, language: null })] },
      [B]: { items: [entry('https://one.example', { name: 'Copied name' }), entry('https://three.example')] },
    });
    const access = createIndexerAccess({ fetcher });
    await access.addIndexer(A);
    await access.addIndexer(B);
    const found = await access.search({ text: 'arma', language: 'en', registration: 'open', game: 'Arma 3' });
    expect(found.map((l) => [l.host, l.name, l.indexer])).toEqual([
      ['one.example', 'Name of https://one.example', 'index-a.example'],
      ['two.example:8443', 'Name of https://two.example:8443', 'index-a.example'],
      ['three.example', 'Name of https://three.example', 'index-b.example'],
    ]);
    // The client has not contacted the listed server, so whether it is up is unknown.
    expect(found[1]).toMatchObject({ recruiting: true, language: '', verifiedListing: true, status: 'unknown', latencyMs: null });
    const query = requests.find((u) => u.pathname === '/api/v1/directory/instances')!.searchParams;
    expect(Object.fromEntries(query)).toEqual({ q: 'arma', language: 'en', registration: 'open', game: 'Arma 3', limit: '100' });

    expect((await access.search({ recruitingOnly: true })).map((l) => l.host)).toEqual(['two.example:8443']);
    await access.setIndexerEnabled(A, false);
    expect((await access.search({})).map((l) => l.host)).toEqual(['one.example', 'three.example']);
    await access.removeIndexer(B);
    expect(await access.search({})).toEqual([]);
  });

  it('drops malformed entries and addresses that are not plain origins', async () => {
    const { fetcher } = network({ [A]: { items: [
      entry('https://ok.example'), entry('javascript:alert(1)'), entry('https://x.example/path'),
      { ...entry('https://bad.example'), registration: 'anyone' }, { url: 'https://partial.example' }, 'nonsense',
    ] } });
    const access = createIndexerAccess({ fetcher });
    await access.addIndexer(A);
    expect((await access.search({})).map((l) => l.host)).toEqual(['ok.example']);
  });

  it('keeps results from indexers that answered, and fails only when none did', async () => {
    const indexers: Record<string, { items?: unknown[] } | null> = { [A]: { items: [entry('https://one.example')] }, [B]: {} };
    const access = createIndexerAccess({ fetcher: network(indexers).fetcher });
    await access.addIndexer(A);
    await access.addIndexer(B);
    indexers[B] = null;
    expect((await access.search({})).map((l) => l.host)).toEqual(['one.example']);
    indexers[A] = null;
    await expect(access.search({})).rejects.toMatchObject({ code: 'indexers_unavailable' });
  });

  it('reads every page of an indexer, up to a bound', async () => {
    const items = Array.from({ length: 7 }, (_, n) => entry(`https://s${n}.example`));
    const { fetcher, requests } = network({ [A]: { items, pageSize: 3 } });
    const access = createIndexerAccess({ fetcher });
    await access.addIndexer(A);
    expect((await access.search({})).map((l) => l.host)).toEqual(items.map((_, n) => `s${n}.example`));
    const cursors = requests.filter((u) => u.pathname.endsWith('/instances')).map((u) => u.searchParams.get('cursor'));
    expect(cursors).toEqual([null, '3', '6']);

    // An indexer that always offers another page is read five pages deep, no further.
    const endless = network({ [B]: { items, pageSize: 1, endless: true } });
    const bounded = createIndexerAccess({ fetcher: endless.fetcher });
    await bounded.addIndexer(B);
    await bounded.search({});
    expect(endless.requests.filter((u) => u.pathname.endsWith('/instances'))).toHaveLength(5);
  });

  it('keeps the pages already read when a later page fails', async () => {
    const items = Array.from({ length: 7 }, (_, n) => entry(`https://s${n}.example`));
    const { fetcher } = network({ [A]: { items, pageSize: 3, failAt: '3' } });
    const access = createIndexerAccess({ fetcher });
    await access.addIndexer(A);
    expect((await access.search({})).map((l) => l.host)).toEqual(['s0.example', 's1.example', 's2.example']);
  });

  it('keeps every change when changes overlap', async () => {
    const storage = memoryStore();
    const { fetcher } = network({ [A]: {}, [B]: {} });
    const access = createIndexerAccess({ fetcher, storage });
    await Promise.all([access.addIndexer(A), access.addIndexer(B)]);
    expect((await access.listIndexers()).map((i) => i.id).sort()).toEqual([A, B]);
    await Promise.all([access.setIndexerEnabled(A, false), access.removeIndexer(B)]);
    expect(await access.listIndexers()).toEqual([{ id: A, host: 'index-a.example', name: 'index-a.example', enabled: false }]);
  });

  it('calls a host that answers with something other than capabilities not an indexer', async () => {
    const { fetcher } = network({ [A]: { caps: { hello: 'world' } } });
    await expect(createIndexerAccess({ fetcher }).addIndexer(A)).rejects.toMatchObject({ code: 'not_an_indexer' });
  });
});
