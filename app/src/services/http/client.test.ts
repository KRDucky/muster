import { describe, expect, it, vi } from 'vitest';
import { createHttpClient, normalizeServerOrigin } from './client';
import { createHttpServices } from './createHttpServices';

const capabilities = {
  software: 'muster', version: '0.1.0', instanceId: 'instance-1',
  apiVersions: ['v99', 'v1'], features: ['communities', 'future.feature'],
  instance: { name: 'Test Server', description: '', accentColor: null },
  registration: 'invite', signIn: { keys: true, steam: false },
  extra: { origin: 'https://ignored.example' },
};

describe('server origin normalization', () => {
  it.each([
    [' Example.COM:443/ ', 'https://example.com'],
    ['http://127.0.0.1:9080', 'http://127.0.0.1:9080'],
    ['http://[::1]:9080/', 'http://[::1]:9080'],
  ])('normalizes %s', (input, origin) => {
    expect(normalizeServerOrigin(input)).toBe(origin);
  });

  it.each(['https://user@example.com', 'ftp://example.com', 'https:///example.com',
    'https://example.com/test', 'https://example.com/?query', 'https://example.com/#',
    'https://example.com/a/..', 'https://example.com\\', ''])('rejects %s', (input) => {
    expect(() => normalizeServerOrigin(input)).toThrow('Enter a server hostname');
  });
});

describe('HTTP client', () => {
  it('negotiates an understood API version and scopes the bearer to authenticated calls', async () => {
    const page = { items: [{ id: '1' }], nextCursor: 'opaque/+?' };
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(capabilities))
      .mockResolvedValueOnce(Response.json(page))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    const getAccessToken = vi.fn(() => 'server-session');
    const client = createHttpClient('https://example.com', { fetcher, getAccessToken });

    const query = new URLSearchParams({ cursor: 'opaque/+?' });
    await expect(client.page('/communities', { query, auth: true, feature: 'communities' })).resolves.toEqual(page);
    await expect(client.request<void>('/auth/logout', { method: 'POST', auth: true })).resolves.toBeUndefined();

    expect(fetcher.mock.calls.map(([url]) => String(url))).toEqual([
      'https://example.com/api/capabilities',
      'https://example.com/api/v1/communities?cursor=opaque%2F%2B%3F',
      'https://example.com/api/v1/auth/logout',
    ]);
    expect(new Headers(fetcher.mock.calls[0]?.[1]?.headers).has('Authorization')).toBe(false);
    expect(new Headers(fetcher.mock.calls[1]?.[1]?.headers).get('Authorization')).toBe('Bearer server-session');
    expect(fetcher.mock.calls[1]?.[1]).toMatchObject({ redirect: 'error', credentials: 'omit' });
    expect(getAccessToken).toHaveBeenCalledTimes(2);
  });

  it('sends a raw file body with its own type and reads a binary answer as a Blob', async () => {
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(capabilities))
      .mockResolvedValueOnce(Response.json({ id: 'f1' }, { status: 201 }))
      .mockResolvedValueOnce(new Response(new Uint8Array([137, 80, 78, 71]), { headers: { 'Content-Type': 'image/png' } }));
    const client = createHttpClient('https://example.com', { fetcher, getAccessToken: () => 't' });
    const file = new Blob([new Uint8Array([1, 2, 3])], { type: 'image/png' });
    await client.request('/channels/c1/files', { method: 'POST', auth: true, raw: file });
    const sent = fetcher.mock.calls[1]?.[1];
    expect(sent?.body).toBe(file);
    expect(new Headers(sent?.headers).get('Content-Type')).toBe('image/png');
    const got = await client.request<Blob>('/files/f1', { auth: true, as: 'blob' });
    expect(got).toBeInstanceOf(Blob);
    expect([...new Uint8Array(await got.arrayBuffer())]).toEqual([137, 80, 78, 71]);
  });

  it('preserves server code, message and validation fields', async () => {
    const failure = { code: 'validation_failed', message: 'Invalid form', fields: { username: 'Too short' } };
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(capabilities))
      .mockResolvedValueOnce(Response.json(failure, { status: 400 }));
    const client = createHttpClient('example.com', { fetcher });

    await expect(client.request('/auth/register', { method: 'POST', body: { username: 'x' } }))
      .rejects.toMatchObject({ ...failure, status: 400 });
    expect(new Headers(fetcher.mock.calls[1]?.[1]?.headers).get('Content-Type')).toBe('application/json');
    expect(fetcher.mock.calls[1]?.[1]?.body).toBe('{"username":"x"}');
  });

  it('handles non-JSON HTTP failures', async () => {
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(capabilities))
      .mockResolvedValueOnce(new Response('<h1>Bad gateway</h1>', { status: 502 }));
    const client = createHttpClient('example.com', { fetcher });

    await expect(client.request('/communities')).rejects.toMatchObject({ code: 'http_error', status: 502 });
  });

  it('rejects unsupported features and invalid paths without sending another request', async () => {
    const fetcher = vi.fn<typeof fetch>().mockResolvedValueOnce(Response.json(capabilities));
    const client = createHttpClient('example.com', { fetcher });

    await expect(client.request('/presence', { feature: 'presence' })).rejects.toMatchObject({ code: 'unsupported_feature' });
    await expect(client.request('/../../admin')).rejects.toMatchObject({ code: 'invalid_endpoint' });
    expect(fetcher).toHaveBeenCalledTimes(1);
  });

  it('rejects unsupported API versions', async () => {
    const fetcher = vi.fn<typeof fetch>().mockResolvedValueOnce(Response.json({ ...capabilities, apiVersions: ['v2'] }));
    const client = createHttpClient('example.com', { fetcher });

    await expect(client.request('/communities')).rejects.toMatchObject({ code: 'unsupported_api_version' });
    expect(fetcher).toHaveBeenCalledTimes(1);
  });

  it('retries capability discovery after a failed probe', async () => {
    const fetcher = vi.fn<typeof fetch>()
      .mockRejectedValueOnce(new TypeError('Connection failed'))
      .mockResolvedValueOnce(Response.json(capabilities));
    const client = createHttpClient('example.com', { fetcher });

    await expect(client.capabilities()).rejects.toThrow('Connection failed');
    await expect(client.capabilities()).resolves.toEqual(capabilities);
  });
});

describe('HTTP discovery service', () => {
  it('probes the connected origin and uses API versions for compatibility', async () => {
    const fetcher = vi.fn<typeof fetch>().mockResolvedValueOnce(Response.json(capabilities));
    const { discovery } = createHttpServices(fetcher);

    await expect(discovery.probe('http://localhost:1234')).resolves.toEqual({
      kind: 'ok', host: 'http://localhost:1234', name: 'Test Server', version: '0.1.0', registration: 'invite',
    });
    expect(String(fetcher.mock.calls[0]?.[0])).toBe('http://localhost:1234/api/capabilities');
  });

  it('does not treat an indexer as a Muster instance', async () => {
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json({ software: 'muster-indexer', version: '0.1.0', apiVersions: ['v1'], features: ['directory'] }));
    const { discovery } = createHttpServices(fetcher);

    await expect(discovery.probe('example.com')).resolves.toMatchObject({ kind: 'incompatible' });
  });
});

describe('HTTP services without binary transport (desktop)', () => {
  it('does not offer files or emotes, so attach and the emote picker stay hidden', async () => {
    const doc = { ...capabilities, features: ['communities', 'files', 'emotes', 'messages'] };
    const fetcher = vi.fn<typeof fetch>(async () => Response.json(doc));
    const origin = 'https://desk.example';
    const desktop = createHttpServices(fetcher, { primaryOrigin: origin, binary: false });
    expect((await desktop.servers.capabilities(origin)).features).toEqual(['communities', 'messages']);
    const web = createHttpServices(fetcher, { primaryOrigin: origin });
    expect((await web.servers.capabilities(origin)).features).toEqual(['communities', 'files', 'emotes', 'messages']);
  });
});
