import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useEffect, useState } from 'react';
import { Gamepad2, Headphones, HeadphoneOff, Mic, MicOff, Monitor, MonitorOff, PhoneOff, SlidersHorizontal, Video, VideoOff, X } from 'lucide-react';
import { services } from '@/services/container';
import { useRooms } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { Button, IconButton } from '@/components/ui/primitives';
import { ShareDialog } from '@/features/voice/ShareDialog';
export function useConnection() {
    const [state, setState] = useState(() => services().realtime.state());
    useEffect(() => services().realtime.subscribe((e) => { if (e.type === 'connection.state')
        setState(e.state); }), []);
    return state;
}
export function ConnectionBanner() {
    const state = useConnection();
    if (state === 'online')
        return null;
    return (_jsxs("div", { role: "status", style: { height: 30, flex: 'none', display: 'flex', alignItems: 'center', gap: 8, padding: '0 12px', borderBottom: '1px solid var(--mu-line)', background: state === 'offline' ? 'oklch(0.7 0.16 25 / 0.14)' : 'oklch(0.8 0.12 80 / 0.12)', fontSize: 12 }, children: [_jsx("strong", { children: state === 'offline' ? 'Offline' : 'Reconnecting…' }), _jsx("span", { style: { color: 'var(--mu-text-2)' }, children: state === 'offline' ? 'Messages you write are kept as drafts.' : 'Voice resumes automatically.' })] }));
}
function Elapsed({ since }) {
    const [, tick] = useState(0);
    useEffect(() => { const t = setInterval(() => tick((n) => n + 1), 1000); return () => clearInterval(t); }, []);
    const s = Math.floor((Date.now() - since) / 1000);
    return _jsxs("span", { className: "mu-mono", style: { fontSize: 11, color: 'var(--mu-text-3)' }, children: [String(Math.floor(s / 60)).padStart(2, '0'), ":", String(s % 60).padStart(2, '0')] });
}
/** Persistent voice + media bar. Present in every workspace; owns no session state itself. */
export function VoiceBar() {
    const s = useSession();
    const conn = useConnection();
    const rooms = useRooms(s.voice?.channelId ?? s.lastVoice?.channelId ?? '').data ?? [];
    const room = rooms.find((r) => r.id === (s.voice?.roomId ?? s.lastVoice?.roomId));
    const gameMode = useSettings((x) => x.gameMode);
    const [sharing, setSharing] = useState(false);
    return (_jsxs("footer", { className: "mu-voicebar", children: [_jsxs("span", { style: { display: 'flex', alignItems: 'center', gap: 6, padding: '0 8px' }, children: [_jsx("span", { style: { width: 8, height: 8, borderRadius: '50%', background: conn === 'online' ? 'var(--mu-ok)' : conn === 'offline' ? 'var(--mu-err)' : 'var(--mu-warn)' } }), _jsx("span", { className: "mu-mono", style: { fontSize: 11 }, children: conn })] }), s.voice && room ? (_jsxs("span", { style: { display: 'flex', alignItems: 'center', gap: 8 }, children: [_jsx("strong", { children: room.name }), _jsx("span", { style: { color: 'var(--mu-text-3)' }, children: s.voice.channelId }), _jsx(Elapsed, { since: s.voice.since }), _jsx(Button, { onClick: () => s.setMode(s.mode === 'push-to-talk' ? 'voice-activation' : 'push-to-talk'), children: s.mode === 'push-to-talk' ? (s.transmitting ? 'PTT · TX' : 'PTT') : 'Voice activation' }), s.whisper && _jsxs("span", { className: "mu-tag", style: { color: 'var(--mu-accent)' }, children: ["Whisper: ", s.whisper.label] }), s.broadcasting && _jsx("span", { className: "mu-tag", style: { color: 'var(--mu-warn)' }, children: "Broadcasting" }), _jsx(IconButton, { icon: PhoneOff, label: "Disconnect from voice", onClick: () => void s.leaveVoice() })] })) : (_jsxs("span", { style: { color: 'var(--mu-text-3)', display: 'flex', gap: 8, alignItems: 'center' }, children: ["Not connected to voice", s.lastVoice && room && _jsxs(Button, { variant: "ghost", onClick: () => void s.joinRoom(s.lastVoice.channelId, s.lastVoice.roomId), children: ["Rejoin ", room.name] })] })), s.call && _jsxs("span", { className: "mu-tag", style: { color: 'var(--mu-ok)' }, children: ["In call \u00B7 ", s.call.title] }), _jsx("span", { style: { flex: 1 } }), _jsx(IconButton, { icon: s.muted ? MicOff : Mic, label: s.muted ? 'Unmute' : 'Mute', shortcut: "Ctrl+Shift+M", pressed: s.muted, tone: "danger", onClick: s.toggleMute }), _jsx(IconButton, { icon: s.deafened ? HeadphoneOff : Headphones, label: s.deafened ? 'Undeafen' : 'Deafen', shortcut: "Ctrl+Shift+D", pressed: s.deafened, tone: "danger", onClick: s.toggleDeafen }), _jsx(IconButton, { icon: s.camera ? Video : VideoOff, label: s.camera ? 'Turn camera off' : 'Turn camera on', pressed: s.camera, onClick: () => void s.toggleCamera() }), _jsx(IconButton, { icon: s.share ? MonitorOff : Monitor, label: s.share ? 'Stop sharing' : 'Share screen or window', pressed: !!s.share, onClick: () => (s.share ? s.stopShare() : setSharing(true)) }), _jsx(IconButton, { icon: SlidersHorizontal, label: "Voice and audio settings", onClick: () => useUi.getState().set({ preferencesOpen: true }) }), _jsx(Button, { icon: Gamepad2, "aria-pressed": gameMode, variant: gameMode ? 'primary' : undefined, onClick: () => useSettings.getState().set({ gameMode: !gameMode }), children: "Game mode" }), _jsx(ShareDialog, { open: sharing, onOpenChange: setSharing })] }));
}
export function Toasts() {
    const toasts = useUi((s) => s.toasts);
    return _jsx("div", { role: "status", "aria-live": "polite", style: { position: 'fixed', left: '50%', bottom: 48, transform: 'translateX(-50%)', display: 'grid', gap: 6, zIndex: 120 }, children: toasts.map((t) => _jsx("div", { className: "mu-toast", children: t.text }, t.id)) });
}
/** Session-level picture-in-picture: survives closing the call or player panel. */
export function PictureInPicture() {
    const pip = useSession((s) => s.pictureInPicture);
    const call = useSession((s) => s.call);
    const setPip = useSession((s) => s.setPip);
    if (!pip)
        return null;
    return (_jsxs("aside", { "aria-label": "Picture-in-picture", style: { position: 'fixed', right: 14, bottom: 48, width: 300, zIndex: 60, background: 'var(--mu-bg-1)', border: '1px solid var(--mu-line-2)', borderRadius: 5, boxShadow: 'var(--mu-shadow)', overflow: 'hidden' }, children: [_jsx("div", { className: "mu-placeholder", style: { aspectRatio: '16/9', borderRadius: 0, border: 0 }, children: pip === 'call' ? call?.title ?? 'Call' : 'Live stream' }), _jsx("div", { style: { display: 'flex', justifyContent: 'flex-end', padding: 4 }, children: _jsx(IconButton, { icon: X, label: "Close picture-in-picture", onClick: () => setPip(null) }) })] }));
}
