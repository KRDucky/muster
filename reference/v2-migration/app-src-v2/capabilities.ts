/**
 * Server capability model (design revision v2).
 * Each Muster server advertises these at connect time. The client hides disabled
 * modules and shows an explanation in panels that depend on them.
 */

export const MODULE_KEYS = [
  'chat', 'announce', 'calendar', 'rules', 'blog', 'media', 'stream', 'welcome',
  'schedule', 'voice', 'video', 'forum', 'list', 'docs', 'poll', 'form',
] as const;
export type ModuleKey = (typeof MODULE_KEYS)[number];

export const MODULE_LABEL: Record<ModuleKey, string> = {
  chat: 'Chat', announce: 'Announcements', calendar: 'Calendar & events', rules: 'Rules', blog: 'Blog',
  media: 'Media galleries', stream: 'Streaming', welcome: 'Welcome', schedule: 'Scheduling', voice: 'Voice',
  video: 'Video', forum: 'Forums', list: 'Lists & tasks', docs: 'Documents', poll: 'Polls', form: 'Forms',
};

/** Channel type → module that must be enabled for it to appear. */
export const CHANNEL_MODULE: Record<string, ModuleKey> = {
  text: 'chat', announce: 'announce', forum: 'forum', voice: 'voice', stream: 'stream', welcome: 'welcome',
  rules: 'rules', calendar: 'calendar', schedule: 'schedule', apply: 'form', form: 'form', poll: 'poll',
  blog: 'blog', media: 'media', list: 'list', docs: 'docs',
};

/** Workspace module type → server module it depends on. */
export const PANEL_MODULE: Partial<Record<string, ModuleKey>> = {
  docTree: 'docs', docEditor: 'docs', toc: 'docs', revisions: 'docs', comments: 'docs', related: 'docs',
  calendar: 'calendar', eventDetail: 'calendar', availability: 'schedule',
  player: 'stream', streamChat: 'stream', streamBrowser: 'stream', broadcast: 'stream', viewers: 'stream',
  call: 'video', transmit: 'voice',
};

export interface CapabilityLimits {
  uploadMb: number;
  voiceRoomCapacity: number;
  maxAudioKbps: number;          // Opus; 256 enables the studio stereo profile
  maxVideoHeight: 720 | 1080 | 1440 | 2160;
  maxFps: 15 | 30 | 60;
  streamKbps: number;            // 0 = streaming not available
  screenShareViewers: number;
  obsIngest: boolean;
  sfuGroupVideo: boolean;
}

export interface ServerCapabilities {
  serverVersion: string;         // semver; client requires >= MIN_SERVER_VERSION
  profile: 'Core' | 'Plus' | 'Full' | 'Custom';
  modules: Record<ModuleKey, boolean>;
  limits: CapabilityLimits;
  /** Only show real-time co-editing UI when true. */
  collaborativeEditing: boolean;
  registration: RegistrationPolicy;
}

export type RegistrationPolicy = 'Open' | 'Invite only' | 'Application' | 'Closed';
export const MIN_SERVER_VERSION = '0.8.0';

export type ConnectionState =
  | 'disconnected' | 'connecting' | 'authenticated' | 'reconnecting'
  | 'incompatible' | 'unavailable' | 'signedout' | 'pending';

/** Label + icon for each state, so status never relies on color alone. */
export const CONNECTION_STATE_META: Record<ConnectionState, { label: string; icon: string; tone: 'ok' | 'warn' | 'err' | 'muted' }> = {
  disconnected: { label: 'Disconnected', icon: 'link_off', tone: 'muted' },
  connecting: { label: 'Connecting…', icon: 'sync', tone: 'warn' },
  authenticated: { label: 'Connected', icon: 'cloud_done', tone: 'ok' },
  reconnecting: { label: 'Reconnecting…', icon: 'sync', tone: 'warn' },
  incompatible: { label: 'Incompatible version', icon: 'error', tone: 'err' },
  unavailable: { label: 'Unavailable', icon: 'cloud_off', tone: 'err' },
  signedout: { label: 'Signed out', icon: 'logout', tone: 'muted' },
  pending: { label: 'Awaiting approval', icon: 'hourglass_top', tone: 'warn' },
};

export const VOICE_PROFILES = [
  { id: 'low', label: 'Low bandwidth', kbps: 24, channels: 'mono' },
  { id: 'std', label: 'Standard', kbps: 64, channels: 'mono' },
  { id: 'high', label: 'High quality', kbps: 96, channels: 'mono' },
  { id: 'broadcast', label: 'Broadcast voice', kbps: 128, channels: 'mono' },
  { id: 'studio', label: 'Studio stereo', kbps: 256, channels: 'stereo' },
] as const;
export const AUDIO_SAMPLE_RATE = 48_000;

export function isModuleEnabled(caps: ServerCapabilities | undefined, key: ModuleKey | undefined): boolean {
  if (!key || !caps) return true;
  return caps.modules[key] !== false;
}

/** The client never sends more than the negotiated limit. */
export function negotiatedAudioKbps(requested: number, caps: ServerCapabilities, roomLimitKbps?: number): number {
  return Math.min(requested, caps.limits.maxAudioKbps, roomLimitKbps ?? Infinity);
}

export function clampShare(req: { height: number; fps: number }, caps: ServerCapabilities) {
  const height = Math.min(req.height, caps.limits.maxVideoHeight);
  const fps = Math.min(req.fps, caps.limits.maxFps);
  return { height, fps, reduced: height < req.height || fps < req.fps };
}

export function isCompatible(serverVersion: string, min = MIN_SERVER_VERSION): boolean {
  const a = serverVersion.split('.').map(Number), b = min.split('.').map(Number);
  for (let i = 0; i < 3; i++) { if ((a[i] ?? 0) !== (b[i] ?? 0)) return (a[i] ?? 0) > (b[i] ?? 0); }
  return true;
}
