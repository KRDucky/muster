import type { DirectoryListing, Indexer } from '@/services/types';
import { SERVER_MODULES, type ServerCapabilities, type ServerConnectionState, type ServerModule } from '@/types/capabilities';

// Fixture data for server connections, capabilities and discovery. Mirrors design-source/v2.

const modules = (on: boolean, overrides: Partial<Record<ServerModule, boolean>> = {}) =>
  ({ ...Object.fromEntries(SERVER_MODULES.map((k) => [k, on])), ...overrides }) as Record<ServerModule, boolean>;

export const capabilities: Record<string, ServerCapabilities> = {
  opsnet: { serverVersion: '0.9.2', profile: 'full', registration: 'application', collaborativeEditing: false, mediaBackend: 'mediasoup', modules: modules(true),
    limits: { uploadMb: 100, voiceRoomCapacity: 64, maxAudioKbps: 256, maxVideoHeight: 2160, maxFps: 60, streamKbps: 12000, screenShareViewers: 50, obsIngest: true, sfuGroupVideo: true } },
  frontier: { serverVersion: '0.9.1', profile: 'plus', registration: 'open', collaborativeEditing: false, mediaBackend: 'mediasoup', modules: modules(true, { streaming: false, documents: false, blog: false, lists: false }),
    limits: { uploadMb: 25, voiceRoomCapacity: 24, maxAudioKbps: 128, maxVideoHeight: 1080, maxFps: 30, streamKbps: 0, screenShareViewers: 10, obsIngest: false, sfuGroupVideo: false } },
  home: { serverVersion: '0.9.2', profile: 'core', registration: 'invite', collaborativeEditing: false, mediaBackend: 'mediasoup', modules: modules(false, { chat: true, voice: true, video: true }),
    limits: { uploadMb: 8, voiceRoomCapacity: 8, maxAudioKbps: 96, maxVideoHeight: 1080, maxFps: 30, streamKbps: 0, screenShareViewers: 4, obsIngest: false, sfuGroupVideo: false } },
  milsim: { serverVersion: '0.9.0', profile: 'plus', registration: 'application', collaborativeEditing: false, mediaBackend: 'mediasoup', modules: modules(true, { streaming: false }),
    limits: { uploadMb: 50, voiceRoomCapacity: 48, maxAudioKbps: 128, maxVideoHeight: 1440, maxFps: 60, streamKbps: 0, screenShareViewers: 20, obsIngest: false, sfuGroupVideo: true } },
};

export const initialConnectionState: Record<string, ServerConnectionState> = {
  opsnet: 'authenticated', frontier: 'authenticated', home: 'authenticated', milsim: 'signed-out', vega: 'incompatible',
};

export const indexers: Indexer[] = [
  { id: 'ix1', host: 'index.muster.gg', name: 'Community index', enabled: true },
  { id: 'ix2', host: 'eu.discovery.example', name: 'Regional index (EU)', enabled: true },
  { id: 'ix3', host: 'lan', name: 'Local network (mDNS)', enabled: false },
];

export const listings: DirectoryListing[] = [
  { id: 'l-opsnet', host: 'opsnet.eu', name: 'OpsNet', description: 'Hosts Vanguard Collective and other milsim and space-sim groups.', games: ['Star Citizen', 'Arma Reforger', 'Helldivers 2'], tags: ['milsim', 'operations'], language: 'English', region: 'EU', recruiting: true, registration: 'application', memberCount: 18400, status: 'online', latencyMs: 24, verifiedListing: true, indexer: 'index.muster.gg', serverVersion: '0.9.2' },
  { id: 'l-frontier', host: 'frontier.zone', name: 'Frontier', description: 'Large general gaming server. Open registration.', games: ['Minecraft', 'Star Citizen'], tags: ['casual'], language: 'English', region: 'NA', recruiting: true, registration: 'open', memberCount: 41000, status: 'online', latencyMs: 96, verifiedListing: true, indexer: 'index.muster.gg', serverVersion: '0.9.1' },
  { id: 'l-milsim', host: 'milsim.network', name: 'Task Force Halberd', description: 'Milsim unit with a training pipeline.', games: ['Arma Reforger'], tags: ['milsim', 'training'], language: 'English', region: 'NA', recruiting: true, registration: 'application', memberCount: 268, status: 'online', latencyMs: 110, verifiedListing: false, indexer: 'index.muster.gg', serverVersion: '0.9.0' },
  { id: 'l-deepcore', host: 'deepcore.space', name: 'Deep Core Miners', description: 'Industrial org: mining, refining and hauling.', games: ['Star Citizen'], tags: ['industry'], language: 'English', region: 'NA', recruiting: true, registration: 'open', memberCount: null, status: 'online', latencyMs: 88, verifiedListing: true, indexer: 'eu.discovery.example', serverVersion: '0.9.2' },
  { id: 'l-vega', host: 'vega.community', name: 'Escuadrón Vega', description: 'Comunidad hispanohablante.', games: ['Star Citizen', 'Helldivers 2'], tags: ['spanish'], language: 'Spanish', region: 'LATAM', recruiting: false, registration: 'closed', memberCount: 310, status: 'online', latencyMs: 160, verifiedListing: false, indexer: 'eu.discovery.example', serverVersion: '0.6.3' },
  { id: 'l-kaiten', host: 'kaiten.jp', name: 'Kaiten Raiders', description: 'Raid scheduling for MMO groups.', games: ['Final Fantasy XIV'], tags: ['raids'], language: 'Japanese', region: 'APAC', recruiting: true, registration: 'invite', memberCount: 920, status: 'offline', latencyMs: null, verifiedListing: true, indexer: 'index.muster.gg', serverVersion: '0.9.1' },
];
