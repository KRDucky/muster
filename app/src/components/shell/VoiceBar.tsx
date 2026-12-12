import { openModule } from '@/features/workspaces/actions';
import { useEffect, useState } from 'react';
import { Gamepad2, Headphones, HeadphoneOff, Mic, MicOff, Monitor, MonitorOff, PhoneOff, SlidersHorizontal, Video, VideoOff, X } from 'lucide-react';
import { services } from '@/services/container';
import type { ConnectionState } from '@/services/types';
import { useRooms } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { Button, IconButton } from '@/components/ui/primitives';
import { ShareDialog } from '@/features/voice/ShareDialog';

export function useConnection(): ConnectionState {
  const [state, setState] = useState<ConnectionState>(() => services().realtime.state());
  useEffect(() => services().realtime.subscribe((e) => { if (e.type === 'connection.state') setState(e.state); }), []);
  return state;
}

export function ConnectionBanner() {
  const state = useConnection();
  if (state === 'online') return null;
  return (
    <output style={{ height: 30, flex: 'none', display: 'flex', alignItems: 'center', gap: 8, padding: '0 12px', borderBottom: '1px solid var(--mu-line)', background: state === 'offline' ? 'oklch(0.7 0.16 25 / 0.14)' : 'oklch(0.8 0.12 80 / 0.12)', fontSize: 12 }}>
      <strong>{state === 'offline' ? 'Offline' : 'Reconnecting…'}</strong>
      <span style={{ color: 'var(--mu-text-2)' }}>{state === 'offline' ? 'Messages you write are kept as drafts.' : 'Voice resumes automatically.'}</span>
    </output>
  );
}

function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => { const t = setInterval(() => setNow(Date.now()), 1000); return () => clearInterval(t); }, []);
  const s = Math.max(0, Math.floor((now - since) / 1000));
  return <span className="mu-mono" style={{ fontSize: 11, color: 'var(--mu-text-3)' }}>{String(Math.floor(s / 60)).padStart(2, '0')}:{String(s % 60).padStart(2, '0')}</span>;
}

/** Persistent voice + media bar. Present in every workspace; owns no session state itself. */
export function VoiceBar() {
  const s = useSession();
  const conn = useConnection();
  const rooms = useRooms(s.voice?.channelId ?? s.lastVoice?.channelId ?? '').data ?? [];
  const room = rooms.find((r) => r.id === (s.voice?.roomId ?? s.lastVoice?.roomId));
  const gameMode = useSettings((x) => x.gameMode);
  const [sharing, setSharing] = useState(false);
  return (
    <footer className="mu-voicebar">
      <span style={{ display: 'flex', alignItems: 'center', gap: 6, padding: '0 8px' }}><span style={{ width: 8, height: 8, borderRadius: '50%', background: conn === 'online' ? 'var(--mu-ok)' : conn === 'offline' ? 'var(--mu-err)' : 'var(--mu-warn)' }} /><span className="mu-mono" style={{ fontSize: 11 }}>{conn}</span></span>
      {s.voice && room ? (
        <span style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <strong>{room.name}</strong><span style={{ color: 'var(--mu-text-3)' }}>{s.voice.channelId}</span><Elapsed since={s.voice.since} />
          <Button onClick={() => s.setMode(s.mode === 'push-to-talk' ? 'voice-activation' : 'push-to-talk')}>{s.mode === 'push-to-talk' ? (s.transmitting ? 'PTT · TX' : 'PTT') : 'Voice activation'}</Button>
          {s.whisper && <span className="mu-tag" style={{ color: 'var(--mu-accent)' }}>Whisper: {s.whisper.label}</span>}
          {s.broadcasting && <span className="mu-tag" style={{ color: 'var(--mu-warn)' }}>Broadcasting</span>}
          {s.activeTarget && <output className="mu-tag" style={{ color: 'var(--mu-accent)' }}>TX → {s.activeTarget.label}</output>}
          {s.receiving && <output className="mu-tag" style={{ color: s.receiving.kind === 'broadcast' ? 'var(--mu-warn)' : 'var(--mu-accent)' }}>{s.receiving.kind === 'broadcast' ? 'Broadcast' : 'Whisper'} from {s.receiving.fromUserId}</output>}
          <IconButton icon={PhoneOff} label="Disconnect from voice" onClick={() => void s.leaveVoice()} />
        </span>
      ) : (
        <span style={{ color: 'var(--mu-text-3)', display: 'flex', gap: 8, alignItems: 'center', minWidth: 0, whiteSpace: 'nowrap' }}><span className="mu-hide-narrow">Not connected to voice</span>{s.lastVoice && room && <Button variant="ghost" onClick={() => void s.joinRoom(s.lastVoice!.channelId, s.lastVoice!.roomId)}>Rejoin {room.name}</Button>}</span>
      )}
      {s.call && <button type="button" className="mu-tag" style={{ color: 'var(--mu-ok)', cursor: 'pointer' }} title="Show the call" onClick={() => openModule('call')}>In call · {s.call.title}</button>}
      <span style={{ flex: 1 }} />
      <IconButton icon={s.muted ? MicOff : Mic} label={s.muted ? 'Unmute' : 'Mute'} shortcut="Ctrl+Shift+M" pressed={s.muted} tone="danger" onClick={s.toggleMute} />
      <IconButton icon={s.deafened ? HeadphoneOff : Headphones} label={s.deafened ? 'Undeafen' : 'Deafen'} shortcut="Ctrl+Shift+D" pressed={s.deafened} tone="danger" onClick={s.toggleDeafen} />
      <IconButton icon={s.camera ? Video : VideoOff} label={s.camera ? 'Turn camera off' : 'Turn camera on'} pressed={s.camera} onClick={() => void s.toggleCamera()} />
      <IconButton icon={s.share ? MonitorOff : Monitor} label={s.share ? 'Stop sharing' : 'Share screen or window'} pressed={!!s.share} onClick={() => (s.share ? s.stopShare() : setSharing(true))} />
      <IconButton icon={SlidersHorizontal} label="Voice and audio settings" onClick={() => useUi.getState().set({ preferencesOpen: true })} />
      <Button icon={Gamepad2} aria-pressed={gameMode} variant={gameMode ? 'primary' : undefined} onClick={() => useSettings.getState().set({ gameMode: !gameMode })}>Game mode</Button>
      <ShareDialog open={sharing} onOpenChange={setSharing} />
    </footer>
  );
}

export function Toasts() {
  const toasts = useUi((s) => s.toasts);
  return <output aria-live="polite" style={{ position: 'fixed', left: '50%', bottom: 48, transform: 'translateX(-50%)', display: 'grid', gap: 6, zIndex: 120 }}>{toasts.map((t) => <span key={t.id} className="mu-toast">{t.text}</span>)}</output>;
}

/** Session-level picture-in-picture: survives closing the call or player panel. */
export function PictureInPicture() {
  const pip = useSession((s) => s.pictureInPicture);
  const call = useSession((s) => s.call);
  const setPip = useSession((s) => s.setPip);
  if (!pip) return null;
  return (
    <aside aria-label="Picture-in-picture" style={{ position: 'fixed', right: 14, bottom: 48, width: 300, zIndex: 60, background: 'var(--mu-bg-1)', border: '1px solid var(--mu-line-2)', borderRadius: 5, boxShadow: 'var(--mu-shadow)', overflow: 'hidden' }}>
      <div className="mu-placeholder" style={{ aspectRatio: '16/9', borderRadius: 0, border: 0 }}>{pip === 'call' ? call?.title ?? 'Call' : 'Live stream'}</div>
      <div style={{ display: 'flex', justifyContent: 'flex-end', padding: 4 }}><IconButton icon={X} label="Close picture-in-picture" onClick={() => setPip(null)} /></div>
    </aside>
  );
}
