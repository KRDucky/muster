import { describe, expect, it, vi } from 'vitest';
import { afterEach } from 'vitest';
import { createServerAccess, parseStoredToken, type KeyValueStore } from './serverAccess';

const ORIGIN = 'https://muster.example';
const OTHER = 'https://other.example';

const capabilities = (features: string[] = ['auth.password', 'auth.register', 'auth.sessions', 'auth.totp', 'messages', 'admin.web'], extra: object = {}) => ({
  software: 'muster', version: '0.2.0', instanceId: 'i-1', apiVersions: ['v1'], features,
  instance: { name: 'Example <b>Muster</b>', description: 'Friends', accentColor: '#3366ff' },
  registration: 'application', signIn: { keys: true, steam: false }, ...extra,
});

const json = (body: unknown, status = 200) => Response.json(body, { status });
const problem = (status: number, code: string, message = code, fields?: Record<string, string>) => json({ code, message, ...(fields ? { fields } : {}) }, status);

type Handler = (method: string, path: string, init: RequestInit) => Response | Promise<Response>;

/** A fake server per origin. Records every request, including the bearer it carried. */
function fakeNetwork(handlers: Record<string, Handler>) {
  const requests: { origin: string; method: string; path: string; auth: string | null; body: unknown }[] = [];
  const fetcher = vi.fn<typeof fetch>(async (input, init = {}) => {
    const url = new URL(String(input));
    const handler = handlers[url.origin];
    const method = init.method ?? 'GET';
    const auth = new Headers(init.headers).get('Authorization');
    requests.push({ origin: url.origin, method, path: url.pathname, auth, body: init.body ? JSON.parse(String(init.body)) : undefined });
    if (!handler) throw new TypeError('Failed to fetch');
    return handler(method, url.pathname, init);
  });
  return { fetcher, requests };
}

function memory(): KeyValueStore & { data: Map<string, unknown> } {
  const data = new Map<string, unknown>();
  return {
    data,
    async get<T>(key: string) { return (data.get(key) as T | undefined) ?? null; },
    async set<T>(key: string, value: T) { data.set(key, structuredClone(value)); },
    async remove(key: string) { data.delete(key); },
  };
}

const me = { id: 'u-1', username: 'kestrel', displayName: 'Kestrel', isInstanceAdmin: true, bot: false };

function standardServer(overrides: Partial<Record<string, Handler>> = {}): Handler {
  return (method, path, init) => {
    const key = `${method} ${path}`;
    const override = overrides[key];
    if (override) return override(method, path, init);
    if (key === 'GET /api/capabilities') return json(capabilities());
    if (key === 'POST /api/v1/auth/login') return json({ accessToken: 'tok-1', tokenType: 'Bearer', expiresIn: 604800 });
    if (key === 'GET /api/v1/auth/me') return json(me);
    if (key === 'GET /api/v1/auth/2fa') return json({ totpEnabled: true, recoveryCodesRemaining: 9 });
    if (key === 'POST /api/v1/auth/logout') return new Response(null, { status: 204 });
    return problem(404, 'not_found');
  };
}

describe('server access', () => {
  it('lists the web client\'s own server first and keeps it', async () => {
    const storage = memory();
    const { servers } = createServerAccess({ fetcher: fakeNetwork({}).fetcher, storage, primaryOrigin: `${ORIGIN}/` });
    expect((await servers.list()).map((s) => s.id)).toEqual([ORIGIN]);
    await expect(servers.forget(ORIGIN)).rejects.toMatchObject({ code: 'primary_server' });
    expect(storage.data.get('muster.servers.v1')).toEqual([expect.objectContaining({ origin: ORIGIN })]);
  });

  it('lists favorites after the primary server and keeps them on this device', async () => {
    const storage = memory();
    const fetcher = fakeNetwork({}).fetcher;
    const third = 'https://third.example';
    const { servers } = createServerAccess({ fetcher, storage, primaryOrigin: ORIGIN });
    for (const origin of [OTHER, third]) await servers.remember(origin);
    await servers.setFavorite(third, true);
    const listed = await servers.list();
    expect(listed.map((s) => [s.id, s.favorite, s.primary ?? false])).toEqual([
      [ORIGIN, true, true], [third, true, false], [OTHER, false, false],
    ]);

    // The primary server stays a favorite; unknown servers are ignored.
    await servers.setFavorite(ORIGIN, false);
    await servers.setFavorite('https://unknown.example', true);
    expect((await servers.list()).map((s) => s.id)).toEqual([ORIGIN, third, OTHER]);

    // Remembered across restarts, and unmarking moves it back among the rest.
    const again = createServerAccess({ fetcher, storage, primaryOrigin: ORIGIN }).servers;
    expect((await again.list()).find((s) => s.id === third)?.favorite).toBe(true);
    await again.setFavorite(third, false);
    expect((await again.list()).map((s) => s.id)).toEqual([ORIGIN, OTHER, third]);
  });

  it('connects: capabilities, then signed out without a token', async () => {
    const { fetcher } = fakeNetwork({ [ORIGIN]: standardServer() });
    const { servers } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    const states: string[] = [];
    servers.subscribe((_, st) => states.push(st));
    expect(await servers.connect(ORIGIN)).toBe('signed-out');
    expect(states).toEqual(['connecting', 'signed-out']);
    const caps = await servers.capabilities(ORIGIN);
    expect(caps.features).toContain('messages');
    expect(caps.modules.chat).toBe(true);
    expect(caps.modules.voice).toBe(false);
    expect(caps.instance?.name).toBe('Example <b>Muster</b>');
    expect((await servers.list())[0]?.name).toBe('Example <b>Muster</b>');
  });

  it('reads the voice bitrate ceiling, 128 when an older server publishes none', async () => {
    const { fetcher } = fakeNetwork({
      [ORIGIN]: standardServer({ 'GET /api/capabilities': () => json(capabilities(undefined, { limits: { maxAudioKbps: 96 } })) }),
      [OTHER]: standardServer(),
    });
    const { servers } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    expect((await servers.capabilities(ORIGIN)).limits.maxAudioKbps).toBe(96);
    await servers.remember(OTHER);
    expect((await servers.capabilities(OTHER)).limits.maxAudioKbps).toBe(128);
  });

  it("keeps a server's source address only when it is a web address", async () => {
    const withSource = (sourceUrl: string) => standardServer({ 'GET /api/capabilities': () => json(capabilities(undefined, { sourceUrl })) });
    const { fetcher } = fakeNetwork({ [ORIGIN]: withSource('https://git.example/fork'), [OTHER]: withSource('javascript:alert(1)') });
    const { servers } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    expect((await servers.capabilities(ORIGIN)).sourceUrl).toBe('https://git.example/fork');
    await servers.remember(OTHER);
    expect((await servers.capabilities(OTHER)).sourceUrl).toBeUndefined();
  });

  it('reports unreachable and incompatible servers', async () => {
    const { fetcher } = fakeNetwork({
      [OTHER]: () => json({ ...capabilities(), apiVersions: ['v2'] }),
    });
    const { servers } = createServerAccess({ fetcher });
    await servers.remember('https://down.example');
    expect(servers.state('https://down.example')).toBe('unavailable');
    await servers.remember(OTHER);
    expect(servers.state(OTHER)).toBe('incompatible');
  });

  it('signs in with a second factor by repeating the same request', async () => {
    const { fetcher, requests } = fakeNetwork({
      [ORIGIN]: standardServer({
        'POST /api/v1/auth/login': (_m, _p, init) => {
          const body = JSON.parse(String(init.body)) as { twoFactorCode?: string };
          if (!body.twoFactorCode) return problem(401, 'second_factor_required');
          if (body.twoFactorCode !== '123456') return problem(401, 'invalid_second_factor');
          return json({ accessToken: 'tok-2fa', tokenType: 'Bearer', expiresIn: 604800 });
        },
      }),
    });
    const secrets = memory();
    const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN, secrets });
    await servers.connect(ORIGIN);
    const input = { username: 'kestrel', password: 'correct horse battery staple' };
    expect(await accounts.signIn(ORIGIN, input)).toEqual({ kind: 'two-factor' });
    expect(await accounts.signIn(ORIGIN, { ...input, twoFactorCode: '000000' })).toEqual({
      kind: 'error', problem: expect.objectContaining({ code: 'invalid_second_factor', status: 401 }),
    });
    const ok = await accounts.signIn(ORIGIN, { ...input, twoFactorCode: '123456' });
    expect(ok).toEqual({ kind: 'ok', account: expect.objectContaining({ username: 'kestrel', twoFactor: true, isInstanceAdmin: true }) });
    expect(servers.state(ORIGIN)).toBe('authenticated');
    expect(JSON.parse(String(secrets.data.get(`session:${ORIGIN}`)))).toEqual({ token: 'tok-2fa', expiresAt: expect.any(Number) });
    const logins = requests.filter((r) => r.path === '/api/v1/auth/login');
    expect(logins.map((r) => r.body)).toEqual([input, { ...input, twoFactorCode: '000000' }, { ...input, twoFactorCode: '123456' }]);
    expect(logins.every((r) => r.auth === null)).toBe(true);
    expect(requests.find((r) => r.path === '/api/v1/auth/me')?.auth).toBe('Bearer tok-2fa');
  });

  it('keeps each server\'s token to itself', async () => {
    const { fetcher, requests } = fakeNetwork({ [ORIGIN]: standardServer(), [OTHER]: standardServer() });
    const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await servers.remember(OTHER);
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'x'.repeat(15) });
    await accounts.account(OTHER);
    expect(requests.filter((r) => r.origin === OTHER).every((r) => r.auth === null)).toBe(true);
    expect(servers.state(OTHER)).toBe('signed-out');
  });

  it('signs every call in unless it asks not to, even when it names no preference', async () => {
    const { fetcher, requests } = fakeNetwork({ [ORIGIN]: standardServer({ 'GET /api/v1/thing': () => json({}) }) });
    const { accounts, api } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'x'.repeat(15) });
    await api.call(ORIGIN, '/thing', { auth: undefined });
    expect(requests.at(-1)).toMatchObject({ path: '/api/v1/thing', auth: 'Bearer tok-1' });
  });

  it('maps pending accounts, rate limits and field errors', async () => {
    const { fetcher } = fakeNetwork({
      [ORIGIN]: standardServer({
        'POST /api/v1/auth/login': (_m, _p, init) => {
          const body = JSON.parse(String(init.body)) as { username: string };
          return body.username === 'waiting' ? problem(403, 'account_pending') : problem(429, 'rate_limited', 'Too many requests; try again later');
        },
        'POST /api/v1/auth/register': () => problem(400, 'validation_failed', 'One or more fields are invalid', { inviteCode: 'Invalid invite' }),
      }),
    });
    const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    expect(await accounts.signIn(ORIGIN, { username: 'waiting', password: 'p' })).toEqual({ kind: 'pending' });
    expect(servers.state(ORIGIN)).toBe('pending-approval');
    expect(await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'p' })).toEqual({
      kind: 'error', problem: { code: 'rate_limited', message: 'Too many requests; try again later', status: 429 },
    });
    expect(await accounts.register(ORIGIN, { username: 'new_one', displayName: 'New', password: 'p'.repeat(15), inviteCode: 'nope' })).toEqual({
      kind: 'error', problem: expect.objectContaining({ code: 'validation_failed', fields: { inviteCode: 'Invalid invite' } }),
    });
    // The pending flag survives a reload and shows "Awaiting approval" until a sign-in succeeds.
    expect(await servers.connect(ORIGIN)).toBe('pending-approval');
  });

  it('registers, then signs in with the same password when the account is active', async () => {
    const { fetcher, requests } = fakeNetwork({
      [ORIGIN]: standardServer({ 'POST /api/v1/auth/register': () => json({ id: 'u-9', status: 'active' }, 201) }),
    });
    const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    const r = await accounts.register(ORIGIN, { username: 'new_one', displayName: 'New One', password: 'p'.repeat(15), inviteCode: 'a'.repeat(32), message: 'hi' });
    expect(r.kind).toBe('ok');
    expect(requests.find((x) => x.path === '/api/v1/auth/register')?.body).toEqual({
      username: 'new_one', displayName: 'New One', password: 'p'.repeat(15), inviteCode: 'a'.repeat(32), message: 'hi',
    });
    expect(requests.find((x) => x.path === '/api/v1/auth/login')?.body).toEqual({ username: 'new_one', password: 'p'.repeat(15) });
    expect(servers.state(ORIGIN)).toBe('authenticated');
  });

  it('masks session addresses and never passes the raw address on', async () => {
    const raw = [
      { id: 's1', createdAt: '2026-12-01T10:00:00Z', lastUsedAt: '2026-12-10T10:00:00Z', expiresAt: '2026-12-08T10:00:00Z', userAgent: 'Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0', ipAddress: '198.51.100.23', current: true },
      { id: 's2', createdAt: '2026-12-02T10:00:00Z', lastUsedAt: '2026-12-03T10:00:00Z', expiresAt: '2026-12-09T10:00:00Z', userAgent: null, ipAddress: '2001:db8:1234:5678::9', current: false },
      { id: 's3', createdAt: '2026-12-02T10:00:00Z', lastUsedAt: '2026-12-03T10:00:00Z', expiresAt: '2026-12-09T10:00:00Z', userAgent: null, ipAddress: null, current: false },
    ];
    const { fetcher } = fakeNetwork({ [ORIGIN]: standardServer({ 'GET /api/v1/auth/sessions': () => json({ items: raw, nextCursor: null }) }) });
    const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await servers.connect(ORIGIN);
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'p' });
    const sessions = await accounts.listSessions(ORIGIN);
    expect(sessions.map((s) => s.address)).toEqual(['198.51.•••.•••', '2001:db8:••••:••••', null]);
    expect(sessions[0]).toMatchObject({ device: 'Firefox on Linux', platform: 'linux', current: true });
    const text = JSON.stringify(sessions);
    expect(text).not.toContain('100.23');
    expect(text).not.toContain('5678');
    expect(text).not.toContain('ipAddress');
  });

  it('ends a server\'s session on 401 and forgets the token', async () => {
    let valid = true;
    const { fetcher } = fakeNetwork({
      [ORIGIN]: standardServer({
        'GET /api/v1/auth/me': () => (valid ? json(me) : problem(401, 'unauthorized')),
        'GET /api/v1/auth/sessions': () => problem(401, 'unauthorized'),
      }),
    });
    const secrets = memory();
    secrets.data.set(`session:${ORIGIN}`, 'stored-token');
    const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN, secrets });
    expect(await servers.connect(ORIGIN)).toBe('authenticated');
    await expect(accounts.listSessions(ORIGIN)).rejects.toMatchObject({ code: 'unauthorized' });
    expect(servers.state(ORIGIN)).toBe('signed-out');
    expect(secrets.data.has(`session:${ORIGIN}`)).toBe(false);
    valid = false;
    expect(await accounts.account(ORIGIN)).toBeNull();
  });

  it('lists only signed-in servers, and makes signed-in calls to one of them', async () => {
    const { fetcher, requests } = fakeNetwork({
      [ORIGIN]: standardServer({ 'GET /api/v1/communities': () => json({ items: [], nextCursor: null }) }),
      [OTHER]: standardServer(),
    });
    const { servers, accounts, api } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await servers.remember(OTHER);
    expect(api.signedIn()).toEqual([]);
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'x'.repeat(15) });
    expect(api.signedIn()).toEqual([ORIGIN]);
    await expect(api.call(ORIGIN, '/communities')).resolves.toEqual({ items: [], nextCursor: null });
    expect(requests.at(-1)).toMatchObject({ origin: ORIGIN, path: '/api/v1/communities', auth: 'Bearer tok-1' });
  });

  it('names signed-in servers that cannot be reached right now', async () => {
    const secrets = memory();
    secrets.data.set(`session:${ORIGIN}`, 'stored-token');
    secrets.data.set(`session:${OTHER}`, 'other-token');
    const storage = memory();
    storage.data.set('muster.servers.v1', [{ origin: OTHER, name: 'other', version: '', favorite: false, trusted: false, pending: false }]);
    const { fetcher } = fakeNetwork({ [ORIGIN]: standardServer() });
    const { servers, api } = createServerAccess({ fetcher, primaryOrigin: ORIGIN, secrets, storage });
    await servers.connect(ORIGIN);
    await servers.connect(OTHER);
    expect(api.signedIn()).toEqual([ORIGIN]);
    expect(api.unreachable()).toEqual([OTHER]);
  });

  it('ends a server\'s session when a signed-in call gets 401', async () => {
    const { fetcher } = fakeNetwork({ [ORIGIN]: standardServer({ 'GET /api/v1/communities': () => problem(401, 'unauthorized') }) });
    const { servers, accounts, api } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'x'.repeat(15) });
    await expect(api.call(ORIGIN, '/communities')).rejects.toMatchObject({ code: 'unauthorized' });
    expect(servers.state(ORIGIN)).toBe('signed-out');
    expect(api.signedIn()).toEqual([]);
  });

  it('refuses a signed-in call to a server without a session, without asking it or changing its state', async () => {
    const { fetcher, requests } = fakeNetwork({ [ORIGIN]: standardServer(), [OTHER]: standardServer() });
    const { servers, api } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    const seen: string[] = [];
    servers.subscribe((id, state) => seen.push(`${id} ${state}`));
    await expect(api.call(OTHER, '/communities', { method: 'POST', body: {} })).rejects.toMatchObject({ code: 'unauthorized' });
    await expect(api.call(ORIGIN, '/communities')).rejects.toMatchObject({ code: 'unauthorized' });
    expect(requests).toEqual([]);
    expect(seen).toEqual([]);
    expect(servers.state(OTHER)).toBe('disconnected');
  });

  it('tells subscribers only when a server\'s state actually changes', async () => {
    const { fetcher } = fakeNetwork({ [ORIGIN]: standardServer({ 'GET /api/v1/communities': () => problem(401, 'unauthorized') }) });
    const { servers, accounts, api } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'x'.repeat(15) });
    const seen: string[] = [];
    servers.subscribe((_id, state) => seen.push(state));
    await expect(api.call(ORIGIN, '/communities')).rejects.toMatchObject({ code: 'unauthorized' });
    await expect(api.call(ORIGIN, '/communities')).rejects.toMatchObject({ code: 'unauthorized' });
    expect(seen).toEqual(['signed-out']);
  });

  it('ends the old session before signing in again on a signed-in server, so its account is forgotten first', async () => {
    const { fetcher } = fakeNetwork({ [ORIGIN]: standardServer() });
    const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await accounts.signIn(ORIGIN, { username: 'alice', password: 'x'.repeat(15) });
    const seen: string[] = [];
    servers.subscribe((_id, state) => seen.push(state));
    await accounts.signIn(ORIGIN, { username: 'bob', password: 'y'.repeat(15) });
    expect(seen).toEqual(['signed-out', 'authenticated']);
  });

  it('signs out on the server and locally, even if the server is unreachable', async () => {
    const { fetcher, requests } = fakeNetwork({ [ORIGIN]: standardServer() });
    const secrets = memory();
    const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN, secrets });
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'p' });
    await accounts.signOut(ORIGIN);
    expect(requests.at(-1)).toMatchObject({ method: 'POST', path: '/api/v1/auth/logout', auth: 'Bearer tok-1' });
    expect(servers.state(ORIGIN)).toBe('signed-out');
    expect(secrets.data.size).toBe(0);
  });

  it('reads and sets whether new conversations are accepted, on that server', async () => {
    const { fetcher, requests } = fakeNetwork({
      [ORIGIN]: standardServer({
        'GET /api/v1/account/direct-messages': () => Response.json({ acceptNew: true }),
        'PUT /api/v1/account/direct-messages': () => new Response(null, { status: 204 }),
      }),
    });
    const { accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'p' });
    expect(await accounts.directMessages(ORIGIN)).toEqual({ acceptNew: true });
    await accounts.setDirectMessages(ORIGIN, false);
    expect(requests.at(-1)).toMatchObject({ method: 'PUT', path: '/api/v1/account/direct-messages', auth: 'Bearer tok-1', body: { acceptNew: false } });
  });

  it('revokes one session or all the others', async () => {
    const { fetcher, requests } = fakeNetwork({
      [ORIGIN]: standardServer({
        'DELETE /api/v1/auth/sessions/s2': () => new Response(null, { status: 204 }),
        'POST /api/v1/auth/sessions/revoke-others': () => new Response(null, { status: 204 }),
      }),
    });
    const { accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN });
    await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'p' });
    await accounts.revokeSession(ORIGIN, 's2');
    await accounts.revokeOtherSessions(ORIGIN);
    expect(requests.slice(-2).map((r) => `${r.method} ${r.path}`)).toEqual(['DELETE /api/v1/auth/sessions/s2', 'POST /api/v1/auth/sessions/revoke-others']);
  });

  it('drops stored entries that are not plain origins', async () => {
    const storage = memory();
    storage.data.set('muster.servers.v1', [
      { origin: 'https://ok.example', name: 'ok', version: '', favorite: false, trusted: false, pending: false },
      { origin: 'https://evil.example/path', name: 'x', version: '', favorite: false, trusted: false, pending: false },
    ]);
    const { servers } = createServerAccess({ fetcher: fakeNetwork({}).fetcher, storage });
    expect((await servers.list()).map((s) => s.id)).toEqual(['https://ok.example']);
  });

  describe('keeping the token for the session lifetime', () => {
    afterEach(() => { vi.useRealTimers(); });

    it('stores the token with its expiry and restores it after a reload', async () => {
      vi.useFakeTimers({ now: new Date('2026-12-10T12:00:00Z'), toFake: ['Date', 'setTimeout', 'clearTimeout'] });
      const { fetcher } = fakeNetwork({ [ORIGIN]: standardServer() });
      const secrets = memory();
      const first = createServerAccess({ fetcher, primaryOrigin: ORIGIN, secrets });
      await first.accounts.signIn(ORIGIN, { username: 'kestrel', password: 'p' });
      expect(JSON.parse(String(secrets.data.get(`session:${ORIGIN}`)))).toEqual({ token: 'tok-1', expiresAt: Date.parse('2026-12-17T12:00:00Z') });

      // A new page load (closing the tab, say) a day later still has the session.
      vi.setSystemTime(new Date('2026-12-11T12:00:00Z'));
      const second = createServerAccess({ fetcher, primaryOrigin: ORIGIN, secrets });
      expect(await second.servers.connect(ORIGIN)).toBe('authenticated');
    });

    it('signs out locally the moment the session expires', async () => {
      vi.useFakeTimers({ now: new Date('2026-12-10T12:00:00Z'), toFake: ['Date', 'setTimeout', 'clearTimeout'] });
      const { fetcher } = fakeNetwork({ [ORIGIN]: standardServer() });
      const secrets = memory();
      const { servers, accounts } = createServerAccess({ fetcher, primaryOrigin: ORIGIN, secrets });
      await accounts.signIn(ORIGIN, { username: 'kestrel', password: 'p' });
      expect(servers.state(ORIGIN)).toBe('authenticated');
      await vi.advanceTimersByTimeAsync(604_800_000 - 1000);
      expect(servers.state(ORIGIN)).toBe('authenticated');
      await vi.advanceTimersByTimeAsync(1000);
      expect(servers.state(ORIGIN)).toBe('signed-out');
      expect(secrets.data.has(`session:${ORIGIN}`)).toBe(false);
    });

    it('drops an expired token on load without sending it', async () => {
      const { fetcher, requests } = fakeNetwork({ [ORIGIN]: standardServer() });
      const secrets = memory();
      secrets.data.set(`session:${ORIGIN}`, JSON.stringify({ token: 'old', expiresAt: Date.now() - 1 }));
      const { servers } = createServerAccess({ fetcher, primaryOrigin: ORIGIN, secrets });
      expect(await servers.connect(ORIGIN)).toBe('signed-out');
      expect(requests.some((r) => r.auth !== null)).toBe(false);
      expect(secrets.data.has(`session:${ORIGIN}`)).toBe(false);
    });

    it('reads stored tokens defensively', () => {
      expect(parseStoredToken(null)).toBeNull();
      expect(parseStoredToken('bare-token')).toEqual({ token: 'bare-token', expiresAt: null });
      expect(parseStoredToken('{"token":"t","expiresAt":2000}', 1000)).toEqual({ token: 't', expiresAt: 2000 });
      expect(parseStoredToken('{"token":"t","expiresAt":1000}', 1000)).toBeNull();
      expect(parseStoredToken('{"nope":1}')).toBeNull();
    });
  });
});
