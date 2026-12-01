/**
 * Simulated media adapter. Emits speaking/quality events on a timer so the UI
 * can be built without Jitsi. Replace with JitsiMediaService (see docs/INTEGRATION.md).
 */
export function createMockMediaService(participants) {
    const listeners = new Set();
    const emit = (e) => listeners.forEach((l) => l(e));
    let timer = null;
    let muted = false;
    let transmitting = false;
    const startTicker = () => {
        if (timer)
            return;
        let tick = 0;
        timer = setInterval(() => {
            tick++;
            participants().forEach((id, i) => emit({ type: 'speaking', userId: id, speaking: (tick + i * 3) % 5 === 0 }));
            emit({ type: 'speaking', userId: 'kestrel', speaking: !muted && transmitting });
            emit({ type: 'quality', quality: { level: 3, rttMs: 22 + (tick % 5), packetLossPct: 0, bitrateKbps: 128 } });
        }, 900);
    };
    const stopTicker = () => { if (timer)
        clearInterval(timer); timer = null; };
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
        async joinVoiceRoom() { startTicker(); },
        async leaveVoice() { stopTicker(); },
        setMuted(m) { muted = m; },
        setDeafened() { },
        setTransmitting(on) { transmitting = on; },
        setWhisper() { },
        setBroadcast() { },
        setParticipantVolume() { },
        async applyAudioSettings() { },
        async startCamera() { },
        stopCamera() { },
        async startShare() { },
        stopShare() { },
        async startCall() { startTicker(); return { callId: `call-${Date.now()}` }; },
        endCall() { },
        subscribe(l) { listeners.add(l); return () => listeners.delete(l); },
    };
}
