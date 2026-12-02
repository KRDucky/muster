import type { MediaEvent, MediaService, ShareResult, WhisperTarget } from '@/services/media';

/**
 * Simulated media adapter. Emits speaking/quality events on a timer so the UI can be built
 * without a media backend. Replace with a LiveKit or Mumble adapter (see docs/INTEGRATION.md).
 * Nothing here touches the microphone, the camera or the screen.
 */
export function createMockMediaService(participants: () => string[]): MediaService {
  const listeners = new Set<(e: MediaEvent) => void>();
  const emit = (e: MediaEvent) => listeners.forEach((l) => l(e));
  let timer: ReturnType<typeof setInterval> | null = null;
  let muted = false;
  let transmitting = false;
  let target: WhisperTarget | null = null;

  const startTicker = () => {
    if (timer) return;
    let tick = 0;
    timer = setInterval(() => {
      tick++;
      participants().forEach((id, i) => emit({ type: 'speaking', userId: id, speaking: (tick + i * 3) % 5 === 0 }));
      emit({ type: 'speaking', userId: 'kestrel', speaking: !muted && (transmitting || target !== null) });
      emit({ type: 'quality', quality: { level: 3, rttMs: 22 + (tick % 5), packetLossPct: 0, bitrateKbps: 128, jitterMs: 3 } });
      if (tick % 17 === 0) emit({ type: 'receiving', kind: tick % 34 === 0 ? 'broadcast' : 'whisper', fromUserId: 'rook', active: true });
      if (tick % 17 === 3) emit({ type: 'receiving', kind: 'whisper', fromUserId: 'rook', active: false });
    }, 900);
  };
  const stopTicker = () => { if (timer) clearInterval(timer); timer = null; };

  return {
    async listDevices() {
      return {
        inputs: [{ id: 'mv7', label: 'Shure MV7 (USB)' }, { id: 'headset', label: 'Headset microphone' }, { id: 'default', label: 'System default' }],
        outputs: [{ id: 'hp', label: 'Headphones (Realtek)' }, { id: 'spk', label: 'Speakers' }, { id: 'default', label: 'System default' }],
        cameras: [{ id: 'cam', label: 'Integrated camera' }],
      };
    },
    async listShareSources() {
      return [
        { id: 'd1', kind: 'screen', label: 'Display 1', detail: '2560 × 1440' },
        { id: 'd2', kind: 'screen', label: 'Display 2', detail: '1920 × 1080' },
        { id: 'w1', kind: 'window', label: 'Star Citizen', detail: 'Game window' },
        { id: 'w2', kind: 'window', label: 'OBS Studio', detail: 'Application' },
        { id: 'a1', kind: 'application', label: 'Browser: Pyro II map', detail: 'Tab' },
      ];
    },
    async joinVoiceRoom() { startTicker(); emit({ type: 'path', path: 'server-forwarded' }); },
    async leaveVoice() { stopTicker(); target = null; },
    setMuted(m) { muted = m; },
    setDeafened() {},
    setTransmitting(on) { transmitting = on; },
    beginTransmit(t) { target = t; },
    endTransmit() { target = null; },
    setWhisper() {},
    setBroadcast() {},
    setParticipantVolume() {},
    async applyAudioSettings() {},
    async startCamera() {},
    stopCamera() {},
    async startShare(o): Promise<ShareResult> {
      const height = Number.parseInt(o.resolution, 10);
      return { height, fps: o.frameRate, reduced: false, encoder: { codec: o.codec ?? 'av1', hardware: o.codec !== 'vp9' } };
    },
    stopShare() {},
    async startCall(_ids, _video, opts) {
      startTicker();
      const path = opts?.forceRelay ? 'turn' : 'p2p';
      emit({ type: 'path', path });
      return { callId: `call-${Date.now()}`, path };
    },
    endCall() {},
    subscribe(l) { listeners.add(l); return () => listeners.delete(l); },
  };
}
