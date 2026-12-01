import type { Id } from '@/types/models';
import type { ConnectionQuality, ShareOptions, TransmitMode, WhisperTarget } from '@/services/media';
/**
 * Communication sessions live here, NOT in panels. Panels only read this store
 * and call its actions, so closing/moving/hiding a panel never ends a call.
 */
export interface SessionState {
    voice: {
        channelId: Id;
        roomId: Id;
        since: number;
    } | null;
    lastVoice: {
        channelId: Id;
        roomId: Id;
    } | null;
    muted: boolean;
    deafened: boolean;
    mode: TransmitMode;
    transmitting: boolean;
    whisper: (WhisperTarget & {
        label: string;
    }) | null;
    broadcasting: boolean;
    speaking: Record<Id, boolean>;
    volumes: Record<Id, number>;
    quality: ConnectionQuality | null;
    camera: boolean;
    share: (ShareOptions & {
        label: string;
    }) | null;
    call: {
        id: Id;
        title: string;
        participantIds: Id[];
        video: boolean;
        since: number;
    } | null;
    pictureInPicture: 'call' | 'stream' | null;
    watchingStreamId: Id | null;
    joinRoom(channelId: Id, roomId: Id): Promise<void>;
    leaveVoice(): Promise<void>;
    toggleMute(): void;
    toggleDeafen(): void;
    setMode(m: TransmitMode): void;
    setTransmitting(on: boolean): void;
    setWhisper(w: SessionState['whisper']): void;
    setBroadcast(on: boolean): void;
    setVolume(userId: Id, pct: number): void;
    toggleCamera(): Promise<void>;
    startShare(o: ShareOptions & {
        label: string;
    }): Promise<void>;
    stopShare(): void;
    startCall(title: string, participantIds: Id[], video: boolean): Promise<void>;
    endCall(): void;
    setPip(p: SessionState['pictureInPicture']): void;
    watch(streamId: Id | null): void;
}
export declare const useSession: import("zustand").UseBoundStore<import("zustand").StoreApi<SessionState>>;
/** Wire media events into the store once at startup. */
export declare function bindMediaEvents(): () => void;
