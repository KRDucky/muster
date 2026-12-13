import type { ChannelType } from './models';
import type { ModuleId } from './workspace';

/**
 * Server capability negotiation. Every Muster server advertises these at connect time.
 * Disabled modules disappear from navigation; panels that depend on them stay in the
 * layout and explain why they are unavailable.
 */

export const SERVER_MODULES = [
  'chat', 'announcements', 'calendar', 'rules', 'blog', 'media', 'streaming', 'welcome',
  'scheduling', 'voice', 'video', 'forums', 'lists', 'documents', 'polls', 'forms',
] as const;
export type ServerModule = (typeof SERVER_MODULES)[number];

export const SERVER_MODULE_LABEL: Record<ServerModule, string> = {
  chat: 'Chat', announcements: 'Announcements', calendar: 'Calendar and events', rules: 'Rules', blog: 'Blog',
  media: 'Media galleries', streaming: 'Streaming', welcome: 'Welcome pages', scheduling: 'Scheduling', voice: 'Voice',
  video: 'Video', forums: 'Forums', lists: 'Lists and tasks', documents: 'Documents', polls: 'Polls', forms: 'Forms and applications',
};

/** Which server module a channel type needs. `null` = always available (direct messages). */
export const CHANNEL_MODULE: Record<ChannelType, ServerModule | null> = {
  text: 'chat', announcement: 'announcements', forum: 'forums', voice: 'voice', stream: 'streaming', welcome: 'welcome',
  rules: 'rules', calendar: 'calendar', scheduling: 'scheduling', application: 'forms', form: 'forms', poll: 'polls',
  blog: 'blog', media: 'media', list: 'lists', documents: 'documents', dm: null, 'group-dm': null, net: 'voice',
};

/** Which server module a workspace panel needs. Panels not listed are always available. */
export const PANEL_MODULE: Partial<Record<ModuleId, ServerModule>> = {
  'forum-board': 'forums',
  'document-tree': 'documents', 'document-editor': 'documents', 'document-outline': 'documents',
  'document-revisions': 'documents', 'document-comments': 'documents', 'document-related': 'documents',
  calendar: 'calendar', 'event-details': 'calendar', availability: 'scheduling',
  'stream-player': 'streaming', 'stream-chat': 'streaming', 'stream-browser': 'streaming', broadcast: 'streaming', viewers: 'streaming',
  call: 'video', 'voice-room': 'voice', 'transmit-targets': 'voice',
};

export type RegistrationPolicy = 'open' | 'invite' | 'application' | 'closed';

export interface CapabilityLimits {
  uploadMb: number;
  voiceRoomCapacity: number;
  /** Opus ceiling. 256 enables the studio stereo profile. No premium tiers. */
  maxAudioKbps: number;
  maxVideoHeight: 720 | 1080 | 1440 | 2160;
  maxFps: 15 | 30 | 60;
  /** 0 = server-side streaming unavailable. */
  streamKbps: number;
  screenShareViewers: number;
  obsIngest: boolean;
  sfuGroupVideo: boolean;
}

export interface ServerCapabilities {
  serverVersion: string;
  profile: 'core' | 'plus' | 'full' | 'custom';
  modules: Record<ServerModule, boolean>;
  limits: CapabilityLimits;
  /** Only show real-time co-editing UI when true. */
  collaborativeEditing: boolean;
  registration: RegistrationPolicy;
  /** Media backend chosen by the operator. The client never assumes one. */
  mediaBackend: 'mediasoup' | 'none';
  /**
   * From a real server only (`GET /api/capabilities`): the exact feature names, the
   * instance's branding (untrusted text) and which sign-in methods are usable.
   * Mock fixtures leave them out; when `features` is present, `limits` are placeholders.
   */
  features?: readonly string[];
  instance?: { name: string; description: string; accentColor: string | null };
  signIn?: { keys: boolean; steam: boolean };
  /** One community per server, created by an administrator; `hasCommunity` once it exists. */
  singleCommunity?: boolean;
  hasCommunity?: boolean;
}

/** Which capability feature turns each module on (brief, Appendix C). Voice and video need the media engine. */
export const MODULE_FEATURE: Record<ServerModule, string> = {
  chat: 'messages', announcements: 'communities', calendar: 'calendar', rules: 'pages', blog: 'blogs',
  media: 'media', streaming: 'streams', welcome: 'pages', scheduling: 'availability', voice: 'media.webrtc',
  video: 'media.webrtc', forums: 'forums', lists: 'tasks', documents: 'documents', polls: 'polls', forms: 'forms',
};

export const hasFeature = (caps: ServerCapabilities | undefined, feature: string) => !!caps?.features?.includes(feature);
/** Whether to offer a feature's controls: a real server must list it; mock fixtures (no feature list) offer everything. */
export const offersFeature = (caps: ServerCapabilities | undefined, feature: string) => !caps?.features || caps.features.includes(feature);

export const MIN_SERVER_VERSION = '0.8.0';

export function isModuleEnabled(caps: ServerCapabilities | undefined, module: ServerModule | null | undefined): boolean {
  if (!module || !caps) return true;
  return caps.modules[module];
}

export const isChannelAvailable = (caps: ServerCapabilities | undefined, type: ChannelType) => isModuleEnabled(caps, CHANNEL_MODULE[type]);

/** The client never sends more than the negotiated limit. */
export function negotiatedAudioKbps(requested: number, caps: ServerCapabilities, roomLimitKbps = Number.POSITIVE_INFINITY): number {
  return Math.min(requested, caps.limits.maxAudioKbps, roomLimitKbps);
}

export function clampShare(req: { height: number; fps: number }, caps: ServerCapabilities) {
  const height = Math.min(req.height, caps.limits.maxVideoHeight);
  const fps = Math.min(req.fps, caps.limits.maxFps);
  return { height, fps, reduced: height < req.height || fps < req.fps };
}

export function isCompatible(serverVersion: string, min = MIN_SERVER_VERSION): boolean {
  const a = serverVersion.split('.').map(Number);
  const b = min.split('.').map(Number);
  for (let i = 0; i < 3; i++) {
    const x = a[i] ?? 0;
    const y = b[i] ?? 0;
    if (x !== y) return x > y;
  }
  return true;
}

/** Per-server connection lifecycle. Each server is authenticated independently. */
export type ServerConnectionState =
  | 'disconnected' | 'connecting' | 'authenticated' | 'reconnecting'
  | 'incompatible' | 'unavailable' | 'signed-out' | 'pending-approval';

export const CONNECTION_STATE_LABEL: Record<ServerConnectionState, string> = {
  disconnected: 'Disconnected', connecting: 'Connecting…', authenticated: 'Connected', reconnecting: 'Reconnecting…',
  incompatible: 'Incompatible version', unavailable: 'Unavailable', 'signed-out': 'Signed out', 'pending-approval': 'Awaiting approval',
};

export const CONNECTION_STATE_TONE: Record<ServerConnectionState, 'ok' | 'warn' | 'err' | 'muted'> = {
  disconnected: 'muted', connecting: 'warn', authenticated: 'ok', reconnecting: 'warn',
  incompatible: 'err', unavailable: 'err', 'signed-out': 'muted', 'pending-approval': 'warn',
};
