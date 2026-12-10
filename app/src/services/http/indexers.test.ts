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

/** Fake indexers by origin: capabilities and one directory page each. `null` = unreachable. */
function network(indexers: Record<string, { caps?: object; items?: unknown[] } | null>) {
  const requests: URL[] = [];
  const fetcher = vi.fn<typeof fetch>(async (input) => {
    const url = new URL(String(input));
    requests.push(url);
    const ix = indexers[url.origin];
    if (!ix) throw new TypeError('Failed to fetch');
    if (url.pathname === '/api/capabilities') return Response.json(ix.caps ?? indexerCaps);
    if (url.pathname === '/api/v1/directory/instances') return Response.json({ items: ix.items ?? [], nextCursor: null });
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
    expect(found[1]).toMatchObject({ recruiting: true, language: '', verifiedListing: true, latencyMs: null });
    const query = requests.find((u) => u.pathname === '/api/v1/directory/instances')!.searchParams;
    expect(Object.fromEntries(query)).toEqual({ q: 'arma', language: 'en', registration: 'open', game: 'Arma 3' });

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
});
