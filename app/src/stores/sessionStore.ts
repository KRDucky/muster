import { create } from 'zustand';
import type { Id } from '@/types/models';
import type { ConnectionQuality, ShareOptions, TransmitMode, WhisperTarget } from '@/services/media';
import { media } from '@/services/container';

/**
 * Communication sessions live here, NOT in panels. Panels only read this store
 * and call its actions, so closing/moving/hiding a panel never ends a call.
 */
export interface SessionState {
  voice: { channelId: Id; roomId: Id; since: number } | null;
  lastVoice: { channelId: Id; roomId: Id } | null;
  muted: boolean;
  deafened: boolean;
  mode: TransmitMode;
  transmitting: boolean;
  whisper: (WhisperTarget & { label: string }) | null;
  broadcasting: boolean;
  speaking: Record<Id, boolean>;
  volumes: Record<Id, number>;
  quality: ConnectionQuality | null;
  camera: boolean;
  share: (ShareOptions & { label: string }) | null;
  call: { id: Id; title: string; participantIds: Id[]; video: boolean; since: number } | null;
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
  startShare(o: ShareOptions & { label: string }): Promise<void>;
  stopShare(): void;
  startCall(title: string, participantIds: Id[], video: boolean): Promise<void>;
  endCall(): void;
  setPip(p: SessionState['pictureInPicture']): void;
  watch(streamId: Id | null): void;
}

export const useSession = create<SessionState>()((set, get) => ({
  voice: null, lastVoice: { channelId: 'fleet-comms', roomId: 'alpha' }, muted: false, deafened: false, mode: 'push-to-talk', transmitting: false,
  whisper: null, broadcasting: false, speaking: {}, volumes: {}, quality: null, camera: false, share: null, call: null, pictureInPicture: null, watchingStreamId: 's1',

  async joinRoom(channelId, roomId) {
    await media().joinVoiceRoom(roomId);
    const since = get().voice?.since ?? Date.now(); // switching rooms keeps the session clock
    set({ voice: { channelId, roomId, since }, lastVoice: { channelId, roomId }, whisper: null });
  },
  async leaveVoice() { await media().leaveVoice(); set({ voice: null, whisper: null, broadcasting: false, speaking: {} }); },
  toggleMute() { const muted = !get().muted; media().setMuted(muted); set({ muted, deafened: muted ? get().deafened : false }); },
  toggleDeafen() { const deafened = !get().deafened; media().setDeafened(deafened); if (deafened) media().setMuted(true); set({ deafened, muted: deafened || get().muted }); },
  setMode(mode) { set({ mode }); },
  setTransmitting(on) { media().setTransmitting(on); set({ transmitting: on }); },
  setWhisper(whisper) { media().setWhisper(whisper); set({ whisper }); },
  setBroadcast(on) { media().setBroadcast(on); set({ broadcasting: on }); },
  setVolume(userId, pct) { media().setParticipantVolume(userId, pct); set({ volumes: { ...get().volumes, [userId]: pct } }); },
  async toggleCamera() { if (get().camera) { media().stopCamera(); set({ camera: false }); } else { await media().startCamera(); set({ camera: true }); } },
  async startShare(o) { await media().startShare(o); set({ share: o }); },
  stopShare() { media().stopShare(); set({ share: null }); },
  async startCall(title, participantIds, video) { const { callId } = await media().startCall(participantIds, video); set({ call: { id: callId, title, participantIds, video, since: Date.now() }, camera: video }); },
  endCall() { media().endCall(); set({ call: null, camera: false, share: null, pictureInPicture: null }); },
  setPip(pictureInPicture) { set({ pictureInPicture }); },
  watch(watchingStreamId) { set({ watchingStreamId }); },
}));

/** Wire media events into the store once at startup. */
export function bindMediaEvents(): () => void {
  return media().subscribe((e) => {
    if (e.type === 'speaking') useSession.setState((s) => (s.speaking[e.userId] === e.speaking ? s : { speaking: { ...s.speaking, [e.userId]: e.speaking } }));
    if (e.type === 'quality') useSession.setState({ quality: e.quality });
    if (e.type === 'disconnected') useSession.setState({ voice: null });
  });
}
