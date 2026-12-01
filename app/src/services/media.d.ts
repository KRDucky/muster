import type { Id } from '@/types/models';
/**
 * Media transport abstraction. The prototype ships MockMediaService; production
 * wires JitsiMediaService (lib-jitsi-meet / IFrame API) behind the same interface.
 * No custom WebRTC engine: Jitsi owns transport, SFU and codecs.
 */
export type Resolution = '720p' | '1080p' | '1440p' | '2160p';
export type FrameRate = 15 | 30 | 60;
export type ShareSourceKind = 'screen' | 'window' | 'application';
export interface ShareSource {
    id: string;
    kind: ShareSourceKind;
    label: string;
    detail: string;
}
export interface ShareOptions {
    sourceId: string;
    resolution: Resolution;
    frameRate: FrameRate;
    systemAudio: boolean;
}
export interface MediaDevices {
    inputs: {
        id: string;
        label: string;
    }[];
    outputs: {
        id: string;
        label: string;
    }[];
    cameras: {
        id: string;
        label: string;
    }[];
}
export type TransmitMode = 'push-to-talk' | 'voice-activation';
export interface AudioSettings {
    inputDeviceId: string;
    outputDeviceId: string;
    mode: TransmitMode;
    activationThresholdDb: number;
    noiseSuppression: boolean;
    echoCancellation: boolean;
    opusBitrateKbps: 32 | 64 | 96 | 128 | 256;
}
export type WhisperTarget = {
    kind: 'user';
    userId: Id;
} | {
    kind: 'room';
    roomId: Id;
} | {
    kind: 'group';
    label: string;
    roomIds: Id[];
};
export interface ConnectionQuality {
    level: 0 | 1 | 2 | 3;
    rttMs: number;
    packetLossPct: number;
    bitrateKbps: number;
}
export type MediaEvent = {
    type: 'speaking';
    userId: Id;
    speaking: boolean;
} | {
    type: 'quality';
    quality: ConnectionQuality;
} | {
    type: 'participants';
    roomId: Id;
    userIds: Id[];
} | {
    type: 'disconnected';
    reason: string;
};
export interface MediaService {
    listDevices(): Promise<MediaDevices>;
    listShareSources(): Promise<ShareSource[]>;
    /** Joining a room while in another switches rooms without dropping the session. */
    joinVoiceRoom(roomId: Id): Promise<void>;
    leaveVoice(): Promise<void>;
    setMuted(muted: boolean): void;
    setDeafened(deafened: boolean): void;
    setTransmitting(on: boolean): void;
    setWhisper(target: WhisperTarget | null): void;
    setBroadcast(on: boolean): void;
    setParticipantVolume(userId: Id, percent: number): void;
    applyAudioSettings(s: AudioSettings): Promise<void>;
    startCamera(): Promise<void>;
    stopCamera(): void;
    startShare(o: ShareOptions): Promise<void>;
    stopShare(): void;
    startCall(participantIds: Id[], video: boolean): Promise<{
        callId: Id;
    }>;
    endCall(): void;
    subscribe(listener: (e: MediaEvent) => void): () => void;
}
