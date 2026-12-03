import type { ConnectionState, RegistrationPolicy, ServerCapabilities } from './capabilities';

/**
 * Typed service contracts for design revision v2.
 * The UI talks only to these interfaces. Mock adapters live in ./mockServices.ts.
 * Every call is scoped to one server (`serverId`): there is no cross-server identity,
 * authentication, presence or message sync.
 */

export type ServerId = string;
export type Id = string;

// ---------- servers & discovery ----------
export interface DirectoryListing {
  id: string; host: string; name: string; description: string; bannerUrl?: string; iconUrl?: string;
  games: string[]; tags: string[]; language: string; region: string; category: string;
  recruiting: boolean; registration: RegistrationPolicy; features: string[];
  memberCount: number | null; onlineCount: number | null;   // null = not published
  status: 'online' | 'offline'; latencyMs: number | null;
  /** Indexer checked domain control. NOT a security review. */
  verifiedListing: boolean; indexer: string; serverVersion: string;
}
export interface Indexer { id: string; host: string; name: string; enabled: boolean }
export interface DirectoryQuery {
  text?: string; language?: string; region?: string; category?: string;
  registration?: RegistrationPolicy; feature?: string; recruitingOnly?: boolean;
}

export interface DiscoveryService {
  listIndexers(): Promise<Indexer[]>;
  addIndexer(host: string): Promise<Indexer>;
  setIndexerEnabled(id: string, enabled: boolean): Promise<void>;
  removeIndexer(id: string): Promise<void>;
  search(q: DirectoryQuery): Promise<DirectoryListing[]>;
  /** Direct probe of a host; never goes through an indexer. */
  probe(hostOrUrl: string): Promise<
    | { kind: 'ok'; host: string; name: string; version: string; registration: RegistrationPolicy }
    | { kind: 'incompatible'; host: string; version: string }
    | { kind: 'unreachable'; host: string }
    | { kind: 'invalid'; input: string }>;
  parseInvite(link: string): { host: string; code: string } | null;
}

// ---------- per-server connection & accounts ----------
export interface RememberedServer { id: ServerId; host: string; name: string; version: string; profile?: string; trustedByUser: boolean; favorite: boolean; lastVisited?: string }
export interface ServerAccount { serverId: ServerId; displayName: string; username: string; email?: string; avatarUrl?: string; twoFactor: boolean }
export interface Session { id: Id; device: string; platform: 'windows' | 'linux' | 'macos' | 'web'; lastActive: string; current: boolean }

export interface ConnectionService {
  list(): Promise<RememberedServer[]>;
  state(serverId: ServerId): ConnectionState;
  subscribe(cb: (serverId: ServerId, state: ConnectionState) => void): () => void;
  connect(serverId: ServerId): Promise<void>;
  disconnect(serverId: ServerId): Promise<void>;
  capabilities(serverId: ServerId): Promise<ServerCapabilities>;
  setTrusted(serverId: ServerId, trusted: boolean): Promise<void>;   // local only
}

export type SignInResult = { kind: 'ok'; account: ServerAccount } | { kind: 'twoFactorRequired'; challenge: string } | { kind: 'error'; message: string };
export interface AccountService {
  signIn(serverId: ServerId, user: string, password: string): Promise<SignInResult>;
  verifyTwoFactor(serverId: ServerId, challenge: string, code: string): Promise<SignInResult>;
  register(serverId: ServerId, input: { displayName: string; username: string; password: string; email?: string; inviteCode?: string; application?: Record<string, string> }): Promise<{ kind: 'ok'; account: ServerAccount } | { kind: 'pending'; applicationId: Id } | { kind: 'error'; message: string }>;
  requestPasswordReset(serverId: ServerId, userOrEmail: string): Promise<void>;   // always resolves; no account enumeration
  signOut(serverId: ServerId): Promise<void>;
  account(serverId: ServerId): Promise<ServerAccount | null>;
  updateProfile(serverId: ServerId, patch: Partial<Pick<ServerAccount, 'displayName' | 'email' | 'avatarUrl'>>): Promise<ServerAccount>;
  setTwoFactor(serverId: ServerId, enabled: boolean): Promise<void>;
  listSessions(serverId: ServerId): Promise<Session[]>;
  revokeSession(serverId: ServerId, sessionId: Id): Promise<void>;
  revokeOtherSessions(serverId: ServerId): Promise<void>;
  listApplications(): Promise<{ id: Id; serverId: ServerId; what: string; status: 'pending' | 'approved' | 'denied' | 'blocked'; submitted: string }[]>;
}

// ---------- Steam (optional) ----------
export type SteamState = 'notinstalled' | 'disconnected' | 'connected' | 'unauthorized' | 'unsupported';
export interface SteamFriend { steamId: string; name: string; status: 'Online' | 'Away' | 'In-game' | 'Offline'; game?: string; joinable: boolean }
export interface SteamService {
  state(): SteamState;
  connect(): Promise<SteamState>;          // OpenID in system browser
  disconnect(): Promise<void>;
  profile(): Promise<{ name: string; avatarUrl: string } | null>;
  friends(): Promise<SteamFriend[]>;
  /** Steam conversations are never merged with Muster conversations. */
  openConversation(steamId: string): Promise<{ channelId: string; provider: 'steam' }>;
  joinGame(steamId: string): Promise<void>;
  invite(steamId: string): Promise<void>;
}

// ---------- voice, whisper, calls ----------
export type TransmitTargetKind = 'current' | 'room' | 'user' | 'group' | 'role' | 'broadcast';
export interface TransmitTarget { id: Id; kind: TransmitTargetKind; label: string; hotkey: string; targetIds: Id[] }
export interface VoiceSession {
  serverId: ServerId; channelId: Id; roomId: Id;
  /** Survives layout changes and panel closes; only leave() ends it. */
  readonly persistent: true;
}
export interface VoiceDiagnostics { codec: 'opus'; sampleRate: 48000; channels: 1 | 2; bitrateKbps: number; latencyMs: number; jitterMs: number; packetLossPct: number; transport: 'server-forwarded' }
export interface VoiceService {
  join(serverId: ServerId, channelId: Id, roomId: Id): Promise<VoiceSession>;
  leave(): Promise<void>;
  setMuted(m: boolean): void; setDeafened(d: boolean): void;
  setUserVolume(userId: Id, pct: number): void; setUserMuted(userId: Id, muted: boolean): void;
  listTargets(): Promise<TransmitTarget[]>;
  saveTarget(t: TransmitTarget): Promise<void>;
  beginTransmit(targetId: Id): void; endTransmit(targetId: Id): void;
  onReceive(cb: (e: { kind: 'whisper' | 'broadcast'; fromUserId: Id }) => void): () => void;
  diagnostics(): Promise<VoiceDiagnostics | null>;   // null when not in voice
}

export type CallMode = 'p2p' | 'turn' | 'sfu' | 'external';
export type CallState = 'ringing' | 'incoming' | 'connected' | 'reconnecting' | 'ended';
export interface CallService {
  start(serverId: ServerId, peerOrRoom: Id, opts: { video: boolean }): Promise<{ callId: Id; mode: CallMode }>;
  accept(callId: Id, opts: { video: boolean }): Promise<void>;
  decline(callId: Id): Promise<void>;
  end(callId: Id): Promise<void>;
  onState(cb: (callId: Id, state: CallState, mode: CallMode) => void): () => void;
  /** Never exposes peer IP addresses to the UI. */
  forceRelay(enabled: boolean): void;
}

export interface ShareRequest {
  source: { kind: 'display' | 'window' | 'application'; id: string };
  systemAudio: boolean; microphone: boolean;
  auto: boolean; height?: 'source' | 720 | 1080 | 1440 | 2160; fps?: 15 | 30 | 60; bitrateMbps?: number;
  codec: 'av1' | 'vp9' | 'h264'; optimize: 'motion' | 'detail'; hideNotifications: boolean;
}
export interface ScreenShareService {
  listSources(kind: ShareRequest['source']['kind']): Promise<{ id: string; label: string; thumbnail?: string }[]>;
  encoders(): Promise<Record<'av1' | 'vp9' | 'h264', { hardware: boolean; name?: string }>>;
  start(req: ShareRequest): Promise<{ height: number; fps: number; reduced: boolean }>;
  stop(): Promise<void>;
}

// ---------- streaming ----------
export type StreamSource = 'p2p' | 'server' | 'obs' | 'external';
export interface StreamService {
  list(serverId?: ServerId): Promise<{ id: Id; title: string; source: StreamSource; provider?: 'twitch' | 'youtube' | 'kick' | 'rumble' | 'odysee'; public: boolean; viewers: number | null; embeddable: boolean }[]>;
  ingest(serverId: ServerId, channelId: Id): Promise<{ rtmpUrl?: string; whipUrl?: string; keyMasked: string }>;
  rotateKey(serverId: ServerId, channelId: Id): Promise<{ keyMasked: string }>;
  /** Copies the key to the clipboard without returning it to UI state. */
  copyKey(serverId: ServerId, channelId: Id): Promise<void>;
}

// ---------- instance admin WebUI (served by the Rust server) ----------
export interface AdminService {
  overview(): Promise<{ version: string; accounts: number; activeNow: number; communities: number; voiceSessions: number; health: { component: string; status: 'ok' | 'warn' | 'error'; detail: string }[]; resources?: Record<string, { used: number; total: number; unit: string }> }>;
  listUsers(q: { text?: string; status?: string; cursor?: string; pageSize: number }): Promise<{ items: { id: Id; username: string; email?: string; role: 'Administrator' | 'Moderator' | 'Member'; status: 'active' | 'suspended' | 'disabled'; lastActive: string; sessions: number }[]; nextCursor: string | null; total: number }>;
  createUser(input: { username: string; email?: string }): Promise<Id>;
  setUserStatus(id: Id, status: 'active' | 'suspended' | 'disabled'): Promise<void>;   // rejects for protected admins
  resetPassword(id: Id): Promise<{ delivered: 'email' | 'one-time-code' }>;
  revokeSessions(id: Id): Promise<void>;
  audit(cursor?: string): Promise<{ at: string; actor: string; action: string; target: string; detail: string }[]>;
  getConfig(): Promise<ServerCapabilities & { name: string; description: string; listed: boolean; publishStats: boolean }>;
  updateConfig(patch: Partial<ServerCapabilities & { name: string; description: string; listed: boolean; publishStats: boolean }>): Promise<void>;
  /** Secrets are write-only: replace or rotate, never read. */
  replaceSecret(name: 'media.apiSecret' | 'turn.sharedSecret' | 'storage.credentials', value: string): Promise<void>;
  rotateSecret(name: 'media.apiSecret' | 'turn.sharedSecret'): Promise<void>;
}
