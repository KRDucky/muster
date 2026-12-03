import type { ConnectionState, ServerCapabilities } from './capabilities';
import { MODULE_KEYS, isCompatible } from './capabilities';
import type { ConnectionService, DirectoryListing, DiscoveryService, Indexer, RememberedServer, ServerId, SteamService, SteamState } from './contracts';

/**
 * Mock adapters for the v2 contracts. Data mirrors design-source/v2/Muster v2.dc.html.
 * Nothing here touches the network. Replace per-service in services/container.ts.
 */

const all = (on: boolean) => Object.fromEntries(MODULE_KEYS.map((k) => [k, on])) as ServerCapabilities['modules'];
const delay = <T,>(v: T, ms = 250) => new Promise<T>((r) => setTimeout(() => r(v), ms));

export const MOCK_CAPS: Record<ServerId, ServerCapabilities> = {
  opsnet: { serverVersion: '0.9.2', profile: 'Full', registration: 'Open', collaborativeEditing: false, modules: all(true),
    limits: { uploadMb: 100, voiceRoomCapacity: 64, maxAudioKbps: 256, maxVideoHeight: 2160, maxFps: 60, streamKbps: 12000, screenShareViewers: 50, obsIngest: true, sfuGroupVideo: true } },
  frontier: { serverVersion: '0.9.1', profile: 'Plus', registration: 'Open', collaborativeEditing: false, modules: { ...all(true), stream: false, docs: false, blog: false },
    limits: { uploadMb: 25, voiceRoomCapacity: 24, maxAudioKbps: 128, maxVideoHeight: 1080, maxFps: 30, streamKbps: 0, screenShareViewers: 10, obsIngest: false, sfuGroupVideo: false } },
  home: { serverVersion: '0.9.2', profile: 'Core', registration: 'Invite only', collaborativeEditing: false, modules: { ...all(false), chat: true, voice: true, video: true },
    limits: { uploadMb: 8, voiceRoomCapacity: 8, maxAudioKbps: 96, maxVideoHeight: 1080, maxFps: 30, streamKbps: 0, screenShareViewers: 4, obsIngest: false, sfuGroupVideo: false } },
};

const SERVERS: RememberedServer[] = [
  { id: 'opsnet', host: 'opsnet.eu', name: 'OpsNet', version: '0.9.2', profile: 'Full', trustedByUser: true, favorite: true },
  { id: 'frontier', host: 'frontier.zone', name: 'Frontier', version: '0.9.1', profile: 'Plus', trustedByUser: true, favorite: false },
  { id: 'home', host: 'nas.home.arpa', name: 'Home server', version: '0.9.2', profile: 'Core', trustedByUser: true, favorite: false },
  { id: 'milsim', host: 'milsim.network', name: 'Task Force Halberd', version: '0.9.0', trustedByUser: false, favorite: true },
  { id: 'kaiten', host: 'kaiten.jp', name: 'Kaiten Raiders', version: '0.6.3', trustedByUser: false, favorite: false },
];

export function createMockConnections(): ConnectionService {
  const st: Record<ServerId, ConnectionState> = { opsnet: 'authenticated', frontier: 'authenticated', home: 'authenticated', milsim: 'disconnected', kaiten: 'incompatible' };
  const subs = new Set<(id: ServerId, s: ConnectionState) => void>();
  const set = (id: ServerId, s: ConnectionState) => { st[id] = s; subs.forEach((f) => f(id, s)); };
  return {
    list: () => delay(SERVERS),
    state: (id) => st[id] ?? 'disconnected',
    subscribe: (cb) => { subs.add(cb); return () => subs.delete(cb); },
    async connect(id) {
      const srv = SERVERS.find((s) => s.id === id);
      if (srv && !isCompatible(srv.version)) { set(id, 'incompatible'); return; }
      set(id, 'connecting'); await delay(null, 1200); set(id, 'authenticated');
    },
    async disconnect(id) { set(id, 'disconnected'); },
    capabilities: (id) => delay(MOCK_CAPS[id] ?? MOCK_CAPS.opsnet),
    async setTrusted(id, trusted) { const s = SERVERS.find((x) => x.id === id); if (s) s.trustedByUser = trusted; },
  };
}

export function createMockDiscovery(listings: DirectoryListing[]): DiscoveryService {
  let indexers: Indexer[] = [
    { id: 'ix1', host: 'index.muster.gg', name: 'Community index', enabled: true },
    { id: 'ix2', host: 'eu.discovery.example', name: 'Regional index (EU)', enabled: true },
    { id: 'ix3', host: 'lan', name: 'Local network discovery (mDNS)', enabled: false },
  ];
  const HOST = /^[a-z0-9-]+(\.[a-z0-9-]+)+$/;
  return {
    listIndexers: () => delay(indexers),
    async addIndexer(host) { const ix = { id: `ix${Date.now()}`, host, name: 'Custom indexer', enabled: true }; indexers = [...indexers, ix]; return ix; },
    async setIndexerEnabled(id, enabled) { indexers = indexers.map((i) => (i.id === id ? { ...i, enabled } : i)); },
    async removeIndexer(id) { indexers = indexers.filter((i) => i.id !== id); },
    async search(q) {
      const on = new Set(indexers.filter((i) => i.enabled).map((i) => i.host));
      const t = q.text?.toLowerCase() ?? '';
      return delay(listings.filter((l) => on.has(l.indexer)
        && (!t || [l.name, l.description, l.host, ...l.games, ...l.tags].join(' ').toLowerCase().includes(t))
        && (!q.language || l.language === q.language) && (!q.region || l.region === q.region)
        && (!q.category || l.category === q.category) && (!q.registration || l.registration === q.registration)
        && (!q.feature || l.features.includes(q.feature)) && (!q.recruitingOnly || l.recruiting)));
    },
    async probe(input) {
      const host = input.trim().replace(/^https?:\/\//, '').split('/')[0].toLowerCase();
      if (!HOST.test(host)) return { kind: 'invalid', input };
      const l = listings.find((x) => x.host === host);
      if (!l || l.status !== 'online') return { kind: 'unreachable', host };
      if (!isCompatible(l.serverVersion)) return { kind: 'incompatible', host, version: l.serverVersion };
      return { kind: 'ok', host, name: l.name, version: l.serverVersion, registration: l.registration };
    },
    parseInvite(link) { const m = link.match(/^(?:https?:\/\/)?([a-z0-9.-]+\.[a-z]{2,})\/invite\/([\w-]+)/i); return m ? { host: m[1].toLowerCase(), code: m[2] } : null; },
  };
}

export function createMockSteam(initial: SteamState = 'disconnected'): SteamService {
  let state = initial;
  return {
    state: () => state,
    async connect() { state = 'connected'; return state; },
    async disconnect() { state = 'disconnected'; },
    profile: async () => (state === 'connected' ? { name: 'kestrel_sc', avatarUrl: '' } : null),
    friends: async () => (state === 'connected' ? [
      { steamId: '1', name: 'ferro_hauls', status: 'In-game', game: 'Star Citizen', joinable: true },
      { steamId: '2', name: 'tarn.exe', status: 'In-game', game: 'Arma Reforger', joinable: true },
      { steamId: '3', name: 'pixelwitch', status: 'Online', joinable: false },
      { steamId: '4', name: 'moth_light', status: 'Offline', joinable: false },
    ] : []),
    openConversation: async (steamId) => ({ channelId: `steam:${steamId}`, provider: 'steam' }),
    async joinGame() {}, async invite() {},
  };
}
