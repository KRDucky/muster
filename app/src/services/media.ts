import type { Id } from '@/types/models';

/**
 * Media transport abstraction: the prototype ships MockMediaService; the real adapter speaks
 * to the Muster server's own media engine (mediasoup, server-forwarded) through the media API
 * (docs/backend/API.md): it creates transports and sends its own tracks, and receives the
 * consumers the server makes for it. Private calls use P2P WebRTC with TURN fallback. Nothing
 * in the UI may import a media SDK; the adapter lives behind this interface.
 * Live microphone access, real screen capture and media transport are out of scope for the prototype.
 */

export type Resolution = '720p' | '1080p' | '1440p' | '2160p';
export type FrameRate = 15 | 30 | 60;
export type ShareSourceKind = 'screen' | 'window' | 'application';
export type VideoCodec = 'av1' | 'vp8' | 'h264';

export interface ShareSource { id: string; kind: ShareSourceKind; label: string; detail: string }
export interface ShareOptions {
  sourceId: string;
  resolution: Resolution;
  frameRate: FrameRate;
  systemAudio: boolean;
  codec?: VideoCodec;
  optimize?: 'motion' | 'detail';
  hideNotifications?: boolean;
}
/** What the adapter actually negotiated (server limits may reduce the request). */
export interface ShareResult { height: number; fps: number; reduced: boolean; encoder: { codec: VideoCodec; hardware: boolean } }

export interface MediaDevices { inputs: { id: string; label: string }[]; outputs: { id: string; label: string }[]; cameras: { id: string; label: string }[] }

export type TransmitMode = 'push-to-talk' | 'voice-activation';

/** Opus profiles. All are available to everyone; the server caps the maximum, never a paywall. */
export const VOICE_PROFILES = [
  { id: 'low', label: 'Low bandwidth', kbps: 24, channels: 1 },
  { id: 'standard', label: 'Standard', kbps: 64, channels: 1 },
  { id: 'high', label: 'High quality', kbps: 96, channels: 1 },
  { id: 'broadcast', label: 'Broadcast voice', kbps: 128, channels: 1 },
  { id: 'studio', label: 'Studio stereo', kbps: 256, channels: 2 },
] as const;
export type VoiceProfileId = (typeof VOICE_PROFILES)[number]['id'];
export const AUDIO_SAMPLE_RATE = 48_000;

export interface AudioProcessing {
  noiseSuppression: boolean;
  echoCancellation: boolean;
  autoGain: boolean;
  noiseGate: boolean;
  noiseGateDb: number;
  equalizer: boolean;
  compressor: boolean;
  limiter: boolean;
}

export interface AudioSettings {
  inputDeviceId: string;
  outputDeviceId: string;
  mode: TransmitMode;
  activationThresholdDb: number;
  profile: VoiceProfileId;
  processing: AudioProcessing;
}

/** Where a transmission goes. `current` = the room you are in. */
export type WhisperTarget =
  | { kind: 'current' }
  | { kind: 'user'; userId: Id }
  | { kind: 'room'; roomId: Id }
  | { kind: 'group'; label: string; roomIds: Id[] }
  | { kind: 'role'; roleId: Id }
  | { kind: 'broadcast'; channelId: Id };

/** A saved, hotkey-bound transmission target (tactical voice). */
export interface TransmitTarget { id: Id; label: string; target: WhisperTarget; hotkey: string }

export interface ConnectionQuality { level: 0 | 1 | 2 | 3; rttMs: number; packetLossPct: number; bitrateKbps: number; jitterMs: number }

/** Media path for calls and channels. Never carries addresses. */
export type MediaPath = 'p2p' | 'turn' | 'server-forwarded';
export const MEDIA_PATH_LABEL: Record<MediaPath, string> = { p2p: 'Direct P2P', turn: 'TURN relayed', 'server-forwarded': 'Server-forwarded' };

export type MediaEvent =
  | { type: 'speaking'; userId: Id; speaking: boolean }
  | { type: 'quality'; quality: ConnectionQuality }
  | { type: 'participants'; roomId: Id; userIds: Id[] }
  | { type: 'receiving'; kind: 'whisper' | 'broadcast'; fromUserId: Id; active: boolean }
  | { type: 'path'; path: MediaPath }
  | { type: 'disconnected'; reason: string };

export interface MediaService {
  listDevices(): Promise<MediaDevices>;
  listShareSources(): Promise<ShareSource[]>;
  /** Joining a room while in another switches rooms without dropping the session. */
  joinVoiceRoom(roomId: Id): Promise<void>;
  leaveVoice(): Promise<void>;
  setMuted(muted: boolean): void;
  setDeafened(deafened: boolean): void;
  /** PTT key state for the current room. */
  setTransmitting(on: boolean): void;
  /** Start/stop transmitting to a specific target while its key is held. */
  beginTransmit(target: WhisperTarget): void;
  endTransmit(): void;
  setWhisper(target: WhisperTarget | null): void;
  setBroadcast(on: boolean): void; // commander broadcast to all rooms of a channel
  setParticipantVolume(userId: Id, percent: number): void;
  applyAudioSettings(s: AudioSettings): Promise<void>;
  startCamera(): Promise<void>;
  stopCamera(): void;
  startShare(o: ShareOptions): Promise<ShareResult>;
  stopShare(): void;
  /** Private calls: P2P first, TURN when direct fails. `forceRelay` hides the peer address. */
  startCall(participantIds: Id[], video: boolean, opts?: { forceRelay?: boolean }): Promise<{ callId: Id; path: MediaPath }>;
  endCall(): void;
  subscribe(listener: (e: MediaEvent) => void): () => void;
}
