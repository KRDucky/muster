import type { Id, Instance } from '@/types/models';
import { MODULE_FEATURE, SERVER_MODULES, type ServerCapabilities, type ServerConnectionState, type ServerModule } from '@/types/capabilities';
import { describeUserAgent, maskAddress } from '@/lib/addresses';
import type { RealtimeSession } from './realtime';
import type {
  AccountService, AccountSession, ApiProblem, Page, RegisterResult, ServerAccount, ServerConnectionService, SignInResult,
} from '../types';
import {
  ApiError, createHttpClient, isInstanceCapabilities, negotiateApiVersion, normalizeServerOrigin, type InstanceCapabilities, type RequestOptions,
} from './client';
import { hostOf } from './scopedId';
import { measureConnection } from './connectionTest';

/**
 * Real server connections and accounts (API.md "Authentication", "Session lifecycle",
 * "Two-factor authentication", "Registration").
 *
 * - Each server is keyed by its origin and has its own account and bearer token.
 *   No identity or token ever crosses servers.
 * - Tokens are kept for the session's own lifetime (`expiresIn` at sign-in, 7 days, not
 *   sliding): stored with their expiry, dropped once it passes, and the server shows
 *   "Signed out" at that moment instead of on the next failed request.
 * - The remembered list lives in `storage`; tokens live in `secrets` (the OS keychain on
 *   desktop), one per origin.
 * - A `401 unauthorized` on any signed-in call ends that server's session: the token is
 *   dropped and the server shows "Signed out".
 */

export interface KeyValueStore {
  get<T>(key: string): Promise<T | null>;
  set<T>(key: string, value: T): Promise<void>;
  remove(key: string): Promise<void>;
}
export interface SecretStore {
  get(key: string): Promise<string | null>;
  set(key: string, value: string): Promise<void>;
  remove(key: string): Promise<void>;
}

export interface ServerAccessOptions {
  fetcher?: typeof fetch;
  storage?: KeyValueStore;
  secrets?: SecretStore;
  /** The web build's own origin: always listed first, and not removable. */
  primaryOrigin?: string;
  /** Connect to every remembered server once the list is loaded (the app does; tests opt out). */
  autoConnect?: boolean;
}

interface StoredServer {
  origin: string;
  name: string;
  version: string;
  favorite: boolean;
  trusted: boolean;
  /** Registered or signed in while the account awaited approval. Cleared by a successful sign-in. */
  pending: boolean;
}

interface LoginResponse { accessToken: string; tokenType: string; expiresIn: number }
interface MeResponse { id: string; username: string; displayName: string; isInstanceAdmin: boolean; bot: boolean }
interface SessionResponse {
  id: string; createdAt: string; lastUsedAt: string; expiresAt: string;
  userAgent: string | null; ipAddress: string | null; current: boolean;
}

const LIST_KEY = 'muster.servers.v1';
const tokenKey = (origin: string) => `session:${origin}`;

/** What `secrets` holds per server. `expiresAt` is epoch milliseconds; `null` for a token stored before expiry was kept. */
interface StoredToken { token: string; expiresAt: number | null }

/** Reads a stored token; a bare string from an earlier build counts as a token with unknown expiry. */
export function parseStoredToken(raw: string | null, now = Date.now()): StoredToken | null {
  if (!raw) return null;
  let value: StoredToken;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== 'object' || parsed === null || typeof (parsed as StoredToken).token !== 'string') return null;
    const { token, expiresAt } = parsed as StoredToken;
    value = { token, expiresAt: typeof expiresAt === 'number' ? expiresAt : null };
  } catch {
    value = { token: raw, expiresAt: null };
  }
  return value.expiresAt !== null && value.expiresAt <= now ? null : value;
}

/** Timers longer than ~24.8 days overflow; sessions last 7, but clamp anyway. */
const MAX_TIMER_MS = 2 ** 31 - 1;

export function memoryStore(): KeyValueStore & SecretStore {
  const map = new Map<string, unknown>();
  return {
    async get<T>(key: string) { return (map.get(key) as T | undefined) ?? null; },
    async set<T>(key: string, value: T) { map.set(key, value); },
    async remove(key: string) { map.delete(key); },
  };
}

const blank = (origin: string): StoredServer => ({ origin, name: hostOf(origin), version: '', favorite: false, trusted: false, pending: false });

/** Converts any failure into the API's own error shape, so the UI always branches on `code`. */
export function toProblem(error: unknown, origin?: string): ApiProblem {
  if (error instanceof ApiError) {
    const problem: ApiProblem = { code: error.code, message: error.message };
    if (error.status !== undefined) problem.status = error.status;
    if (error.fields) problem.fields = error.fields;
    return problem;
  }
  if (error instanceof DOMException && (error.name === 'TimeoutError' || error.name === 'AbortError')) {
    return { code: 'timeout', message: `${origin ? hostOf(origin) : 'The server'} did not answer in time.` };
  }
  return { code: 'network', message: `Could not reach ${origin ? hostOf(origin) : 'the server'}.` };
}

/** Maps the real capability document onto the client's module model, keeping the raw feature list. */
export function capabilitiesFromDocument(doc: InstanceCapabilities): ServerCapabilities {
  const modules = Object.fromEntries(SERVER_MODULES.map((m) => [m, doc.features.includes(MODULE_FEATURE[m])])) as Record<ServerModule, boolean>;
  const media = doc.features.includes('media.webrtc');
  return {
    serverVersion: doc.version,
    profile: 'custom',
    modules,
    // Placeholders, except maxAudioKbps (128 from servers before it was published). The UI shows `features` instead.
    limits: {
      uploadMb: 0, voiceRoomCapacity: 0, maxAudioKbps: typeof doc.limits?.maxAudioKbps === 'number' ? doc.limits.maxAudioKbps : 128, maxVideoHeight: 1080, maxFps: 30,
      streamKbps: 0, screenShareViewers: 0, obsIngest: doc.features.includes('media.whip'), sfuGroupVideo: media,
    },
    collaborativeEditing: false,
    registration: doc.registration,
    mediaBackend: media ? 'mediasoup' : 'none',
    features: [...doc.features],
    instance: { ...doc.instance },
    signIn: { ...doc.signIn },
    // The server chose it, so anything but a web address (javascript: above all) is dropped.
    ...(typeof doc.sourceUrl === 'string' && /^https?:\/\//i.test(doc.sourceUrl) ? { sourceUrl: doc.sourceUrl } : {}),
  };
}

/** Signed-in calls for the live data adapters. */
export interface ServerApi {
  /** A signed-in request to one server; `401 unauthorized` ends that server's session. */
  call<T>(origin: string, path: `/${string}`, settings?: RequestOptions): Promise<T>;
  /** Servers with a session that is up or reconnecting: the primary first, then in the order they were added. */
  signedIn(): string[];
  /** Servers with a session that can't be reached right now (down, or still connecting). Lists say they were left out. */
  unreachable(): string[];
}

export interface ServerAccess { servers: ServerConnectionService; accounts: AccountService; session: RealtimeSession; api: ServerApi }

export function createServerAccess(options: ServerAccessOptions = {}): ServerAccess {
  const fallback = memoryStore();
  const storage = options.storage ?? fallback;
  const secrets = options.secrets ?? fallback;
  const primary = options.primaryOrigin ? normalizeServerOrigin(options.primaryOrigin) : undefined;

  let servers: StoredServer[] = [];
  const tokens = new Map<string, string>();
  const expiryTimers = new Map<string, ReturnType<typeof setTimeout>>();
  const states = new Map<string, ServerConnectionState>();
  const documents = new Map<string, InstanceCapabilities>();
  const clients = new Map<string, ReturnType<typeof createHttpClient>>();
  const subscribers = new Set<(id: Id, state: ServerConnectionState) => void>();

  const setState = (origin: string, state: ServerConnectionState) => {
    // Unchanged states are not news: repeating them lets a subscriber's refetch loop on itself.
    if (states.get(origin) === state) return state;
    states.set(origin, state);
    subscribers.forEach((cb) => cb(origin, state));
    return state;
  };
  const save = () => storage.set(LIST_KEY, servers);
  const find = (origin: string) => servers.find((s) => s.origin === origin);

  const ready = (async () => {
    const stored = (await storage.get<StoredServer[]>(LIST_KEY)) ?? [];
    servers = stored.filter((s) => {
      try { return normalizeServerOrigin(s.origin) === s.origin; } catch { return false; }
    });
    if (primary && !find(primary)) servers.unshift(blank(primary));
    if (primary) servers.sort((a, b) => Number(b.origin === primary) - Number(a.origin === primary));
    await Promise.all(servers.map(async (s) => {
      const raw = await secrets.get(tokenKey(s.origin));
      const token = parseStoredToken(raw);
      if (token) remember(s.origin, token);
      else if (raw) await secrets.remove(tokenKey(s.origin)); // expired or unreadable
    }));
    await save();
  })();
  if (options.autoConnect) void ready.then(() => Promise.all(servers.map((s) => connections.connect(s.origin))));

  /** A fresh client on each connect, so capabilities are read again. */
  const freshClient = (origin: string) => {
    const client = createHttpClient(origin, { fetcher: options.fetcher, getAccessToken: () => tokens.get(origin) ?? null });
    clients.set(origin, client);
    return client;
  };
  const clientFor = (origin: string) => clients.get(origin) ?? freshClient(origin);

  /** Holds a token in memory and ends the session locally when it expires. */
  function remember(origin: string, stored: StoredToken) {
    tokens.set(origin, stored.token);
    clearTimeout(expiryTimers.get(origin));
    if (stored.expiresAt === null) return;
    const timer = setTimeout(() => {
      if (tokens.get(origin) === stored.token) void sessionEnded(origin);
    }, Math.min(Math.max(0, stored.expiresAt - Date.now()), MAX_TIMER_MS));
    expiryTimers.set(origin, timer);
  }

  async function storeToken(origin: string, token: string | null, expiresInSeconds?: number) {
    if (token) {
      const stored: StoredToken = { token, expiresAt: expiresInSeconds ? Date.now() + expiresInSeconds * 1000 : null };
      remember(origin, stored);
      await secrets.set(tokenKey(origin), JSON.stringify(stored));
    } else {
      tokens.delete(origin);
      clearTimeout(expiryTimers.get(origin));
      expiryTimers.delete(origin);
      await secrets.remove(tokenKey(origin));
    }
  }

  /** The session ended on the server (expired, revoked, account changed): forget the token. */
  async function sessionEnded(origin: string) {
    await storeToken(origin, null);
    setState(origin, find(origin)?.pending ? 'pending-approval' : 'signed-out');
  }

  /** A signed-in call. `401 unauthorized` ends this server's session. */
  async function authed<T>(origin: string, path: `/${string}`, settings: RequestOptions = {}): Promise<T> {
    // `auth: false` is for the few public routes a signed-out page reads (invite previews).
    const auth = settings.auth ?? true;
    await ready;
    // No session here (signed out, or a server never added): nothing to ask, and no session to end.
    if (auth && !tokens.has(origin)) throw new ApiError('unauthorized', 'Sign in to this server to continue.');
    try {
      return await clientFor(origin).request<T>(path, { ...settings, auth });
    } catch (error) {
      if (error instanceof ApiError && error.code === 'unauthorized') await sessionEnded(origin);
      throw error;
    }
  }

  async function loadAccount(origin: string): Promise<ServerAccount> {
    const me = await authed<MeResponse>(origin, '/auth/me');
    let twoFactor = false;
    if (documents.get(origin)?.features.includes('auth.totp')) {
      twoFactor = await authed<{ totpEnabled: boolean }>(origin, '/auth/2fa').then((r) => r.totpEnabled, () => false);
    }
    return { serverId: origin, userId: me.id, username: me.username, displayName: me.displayName, email: null, twoFactor, isInstanceAdmin: me.isInstanceAdmin };
  }

  async function markPending(origin: string, pending: boolean) {
    const s = find(origin);
    if (s && s.pending !== pending) { s.pending = pending; await save(); }
  }

  const connections: ServerConnectionService = {
    /** The primary server first, then favorites, then the rest; each group keeps the order servers were added. */
    async list() {
      await ready;
      const rank = (s: StoredServer) => (s.origin === primary ? 0 : s.favorite ? 1 : 2);
      return servers.toSorted((a, b) => rank(a) - rank(b)).map((s): Instance => ({
        id: s.origin, host: hostOf(s.origin), name: s.name, region: '', version: s.version, latencyMs: null,
        communityCount: 0, userCount: 0, trustedByUser: s.trusted, favorite: s.favorite || s.origin === primary,
        ...(s.origin === primary ? { primary: true } : {}),
      }));
    },
    async remember(input) {
      await ready;
      const origin = normalizeServerOrigin(input);
      if (!find(origin)) {
        servers.push(blank(origin));
        await save();
      }
      await connections.connect(origin);
      const listed = (await connections.list()).find((i) => i.id === origin);
      if (!listed) throw new ApiError('not_found', `${hostOf(origin)} was removed.`);
      return listed;
    },
    async forget(origin) {
      await ready;
      if (origin === primary) throw new ApiError('primary_server', 'This web client belongs to this server, so it cannot be removed.');
      if (tokens.has(origin)) await accounts.signOut(origin).catch(() => undefined);
      servers = servers.filter((s) => s.origin !== origin);
      clients.delete(origin);
      documents.delete(origin);
      states.delete(origin);
      await save();
    },
    state: (origin) => states.get(origin) ?? 'disconnected',
    subscribe(cb) { subscribers.add(cb); return () => { subscribers.delete(cb); }; },
    async connect(origin) {
      await ready;
      const stored = find(origin);
      if (!stored) return setState(origin, 'unavailable');
      setState(origin, 'connecting');
      const client = freshClient(origin);
      let doc;
      try {
        doc = await client.capabilities();
      } catch (error) {
        // Not JSON, or JSON that is not a capability document: something else answers at this address.
        return setState(origin, error instanceof ApiError && error.code === 'invalid_response' ? 'incompatible' : 'unavailable');
      }
      if (!isInstanceCapabilities(doc) || !negotiateApiVersion(doc)) return setState(origin, 'incompatible');
      documents.set(origin, doc);
      if (stored.name !== doc.instance.name || stored.version !== doc.version) {
        stored.name = doc.instance.name || hostOf(origin);
        stored.version = doc.version;
        await save();
      }
      if (!tokens.has(origin)) return setState(origin, stored.pending ? 'pending-approval' : 'signed-out');
      try {
        await authed<MeResponse>(origin, '/auth/me');
        return setState(origin, 'authenticated');
      } catch (error) {
        if (error instanceof ApiError && error.code === 'unauthorized') return connections.state(origin);
        return setState(origin, 'unavailable');
      }
    },
    async disconnect(origin) { setState(origin, 'disconnected'); },
    async capabilities(origin) {
      await ready;
      let doc = documents.get(origin);
      if (!doc) {
        const fetched = await clientFor(origin).capabilities();
        if (!isInstanceCapabilities(fetched)) throw new ApiError('incompatible', `${hostOf(origin)} is not a compatible Muster server.`);
        doc = fetched;
        documents.set(origin, doc);
      }
      return capabilitiesFromDocument(doc);
    },
    async setTrusted(origin, trusted) {
      await ready;
      const s = find(origin);
      if (s) { s.trusted = trusted; await save(); }
    },
    async setFavorite(origin, favorite) {
      await ready;
      const s = find(origin);
      if (s && s.favorite !== favorite) { s.favorite = favorite; await save(); }
    },
    // Called after setup, so `api` (below) is there by then.
    testConnection: (origin) => measureConnection(api, origin),
  };

  async function login(origin: string, body: object): Promise<SignInResult> {
    try {
      const response = await clientFor(origin).request<LoginResponse>('/auth/login', { method: 'POST', body, feature: 'auth.password' });
      // Signing in over a live session may be another account: say the old one ended, so its data is dropped.
      if (tokens.has(origin)) setState(origin, 'signed-out');
      await storeToken(origin, response.accessToken, response.expiresIn);
      await markPending(origin, false);
      const account = await loadAccount(origin);
      setState(origin, 'authenticated');
      return { kind: 'ok', account };
    } catch (error) {
      if (error instanceof ApiError && error.code === 'second_factor_required') return { kind: 'two-factor' };
      if (error instanceof ApiError && error.code === 'account_pending') {
        await markPending(origin, true);
        setState(origin, 'pending-approval');
        return { kind: 'pending' };
      }
      return { kind: 'error', problem: toProblem(error, origin) };
    }
  }

  const accounts: AccountService = {
    async signIn(origin, input) {
      await ready;
      const body: Record<string, string> = { username: input.username, password: input.password };
      if (input.twoFactorCode) body.twoFactorCode = input.twoFactorCode;
      return login(origin, body);
    },
    async register(origin, input): Promise<RegisterResult> {
      await ready;
      const body: Record<string, string> = { username: input.username, displayName: input.displayName, password: input.password };
      if (input.email) body.email = input.email;
      if (input.inviteCode) body.inviteCode = input.inviteCode;
      if (input.message) body.message = input.message;
      let status: string;
      try {
        ({ status } = await clientFor(origin).request<{ id: string; status: string }>('/auth/register', { method: 'POST', body, feature: 'auth.register' }));
      } catch (error) {
        return { kind: 'error', problem: toProblem(error, origin) };
      }
      if (status !== 'active') {
        await markPending(origin, true);
        setState(origin, 'pending-approval');
        return { kind: 'pending' };
      }
      // Registering never signs in; the client signs in next with the same password.
      const signedIn = await login(origin, { username: input.username, password: input.password });
      // A brand-new account has no second factor; if the server asks anyway, the person signs in normally.
      if (signedIn.kind === 'two-factor') return { kind: 'error', problem: { code: 'second_factor_required', message: 'Account created. Sign in to continue.' } };
      return signedIn;
    },
    async signOut(origin) {
      await ready;
      if (tokens.has(origin)) {
        await clientFor(origin).request('/auth/logout', { method: 'POST', auth: true }).catch(() => undefined);
      }
      await storeToken(origin, null);
      setState(origin, 'signed-out');
    },
    async account(origin) {
      await ready;
      if (!tokens.has(origin)) return null;
      try {
        return await loadAccount(origin);
      } catch (error) {
        if (error instanceof ApiError && error.code === 'unauthorized') return null;
        throw error;
      }
    },
    async listSessions(origin) {
      await ready;
      const page = await authed<Page<SessionResponse>>(origin, '/auth/sessions', { feature: 'auth.sessions' });
      return page.items.map((s): AccountSession => {
        const device = describeUserAgent(s.userAgent);
        return {
          id: s.id, device: device.name, platform: device.platform, userAgent: s.userAgent,
          // The raw address goes no further than this line.
          address: maskAddress(s.ipAddress),
          createdAt: s.createdAt, lastUsedAt: s.lastUsedAt, expiresAt: s.expiresAt, current: s.current,
        };
      });
    },
    async revokeSession(origin, sessionId) {
      await ready;
      await authed(origin, `/auth/sessions/${encodeURIComponent(sessionId)}`, { method: 'DELETE', feature: 'auth.sessions' });
    },
    async revokeOtherSessions(origin) {
      await ready;
      await authed(origin, '/auth/sessions/revoke-others', { method: 'POST', feature: 'auth.sessions' });
    },
    async directMessages(origin) {
      await ready;
      const answer = await authed<{ acceptNew?: unknown }>(origin, '/account/direct-messages');
      return { acceptNew: answer?.acceptNew !== false };
    },
    async setDirectMessages(origin, acceptNew) {
      await ready;
      await authed(origin, '/account/direct-messages', { method: 'PUT', body: { acceptNew } });
    },
  };

  /** What the realtime sockets need; tokens stay inside this module otherwise. */
  const session: RealtimeSession = {
    token: (origin) => tokens.get(origin) ?? null,
    linkState(origin, up) {
      const state = states.get(origin);
      if (up && state === 'reconnecting') setState(origin, 'authenticated');
      else if (!up && state === 'authenticated') setState(origin, 'reconnecting');
    },
    recheck: (origin) => connections.connect(origin),
  };

  const api: ServerApi = {
    call: authed,
    signedIn: () => servers.map((s) => s.origin).filter((origin) => {
      const state = states.get(origin);
      return tokens.has(origin) && (state === 'authenticated' || state === 'reconnecting');
    }),
    unreachable: () => servers.map((s) => s.origin).filter((origin) => {
      const state = states.get(origin);
      return tokens.has(origin) && (state === 'unavailable' || state === 'connecting');
    }),
  };

  return { servers: connections, accounts, session, api };
}
