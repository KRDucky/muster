import { create } from 'zustand';
import { media } from '@/services/container';
export const useSession = create()((set, get) => ({
    voice: null, lastVoice: { channelId: 'fleet-comms', roomId: 'alpha' }, muted: false, deafened: false, mode: 'push-to-talk', transmitting: false,
    whisper: null, broadcasting: false, speaking: {}, volumes: {}, quality: null, camera: false, share: null, call: null, pictureInPicture: null, watchingStreamId: 's1',
    async joinRoom(channelId, roomId) {
        await media().joinVoiceRoom(roomId);
        const since = get().voice?.since ?? Date.now(); // switching rooms keeps the session clock
        set({ voice: { channelId, roomId, since }, lastVoice: { channelId, roomId }, whisper: null });
    },
    async leaveVoice() { await media().leaveVoice(); set({ voice: null, whisper: null, broadcasting: false, speaking: {} }); },
    toggleMute() { const muted = !get().muted; media().setMuted(muted); set({ muted, deafened: muted ? get().deafened : false }); },
    toggleDeafen() { const deafened = !get().deafened; media().setDeafened(deafened); if (deafened)
        media().setMuted(true); set({ deafened, muted: deafened || get().muted }); },
    setMode(mode) { set({ mode }); },
    setTransmitting(on) { media().setTransmitting(on); set({ transmitting: on }); },
    setWhisper(whisper) { media().setWhisper(whisper); set({ whisper }); },
    setBroadcast(on) { media().setBroadcast(on); set({ broadcasting: on }); },
    setVolume(userId, pct) { media().setParticipantVolume(userId, pct); set({ volumes: { ...get().volumes, [userId]: pct } }); },
    async toggleCamera() { if (get().camera) {
        media().stopCamera();
        set({ camera: false });
    }
    else {
        await media().startCamera();
        set({ camera: true });
    } },
    async startShare(o) { await media().startShare(o); set({ share: o }); },
    stopShare() { media().stopShare(); set({ share: null }); },
    async startCall(title, participantIds, video) { const { callId } = await media().startCall(participantIds, video); set({ call: { id: callId, title, participantIds, video, since: Date.now() }, camera: video }); },
    endCall() { media().endCall(); set({ call: null, camera: false, share: null, pictureInPicture: null }); },
    setPip(pictureInPicture) { set({ pictureInPicture }); },
    watch(watchingStreamId) { set({ watchingStreamId }); },
}));
/** Wire media events into the store once at startup. */
export function bindMediaEvents() {
    return media().subscribe((e) => {
        if (e.type === 'speaking')
            useSession.setState((s) => (s.speaking[e.userId] === e.speaking ? s : { speaking: { ...s.speaking, [e.userId]: e.speaking } }));
        if (e.type === 'quality')
            useSession.setState({ quality: e.quality });
        if (e.type === 'disconnected')
            useSession.setState({ voice: null });
    });
}
