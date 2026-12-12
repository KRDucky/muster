import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { IDockviewPanelProps } from 'dockview-react';
import { ArrowLeft, Lock, Megaphone, MicOff, Monitor, PhoneOff, Plus, PictureInPicture2, Star, Video, VideoOff, MessageSquareShare, Mic } from 'lucide-react';
import type { Channel, VoiceRoom } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { services } from '@/services/container';
import { qk, useChannel, useRooms, useUsers } from '@/hooks/queries';
import { useShell } from '@/stores/shellStore';
import { openChannel } from '@/features/workspaces/actions';
import { useSession } from '@/stores/sessionStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { MEDIA_PATH_LABEL } from '@/services/media';
import { ShareDialog } from './ShareDialog';

/** One room card. Reused by the voice channel grid and the single-room panel. */
function RoomCard({ room, detailed }: { room: VoiceRoom; detailed: boolean }) {
  const s = useSession();
  const members = useUsers(room.participantIds).data ?? [];
  const joined = s.voice?.roomId === room.id;
  const full = room.limit !== null && room.participantIds.length >= room.limit && !joined;
  return (
    <section aria-label={`Voice room ${room.name}`} style={{ border: `1px solid ${joined ? 'var(--mu-accent)' : 'var(--mu-line)'}`, background: joined ? 'var(--mu-accent-soft)' : 'var(--mu-bg-1)', borderRadius: 5, display: 'flex', flexDirection: 'column' }}>
      <header style={{ display: 'flex', alignItems: 'center', gap: 7, padding: '8px 10px', borderBottom: '1px solid var(--mu-line)' }}>
        <strong style={{ flex: 1 }}>{room.name}</strong>
        {room.temporary && <span className="mu-tag" style={{ color: 'var(--mu-text-3)' }}>temporary</span>}
        {room.requiredRole && <Lock size={14} aria-label={`${room.requiredRole} and above`} />}
        <span className="mu-mono" style={{ fontSize: 11, color: 'var(--mu-text-3)' }}>{room.participantIds.length}{room.limit ? `/${room.limit}` : ''}</span>
      </header>
      <ul style={{ listStyle: 'none', margin: 0, padding: '4px 0', flex: 1 }}>
        {members.map((u) => (
          <li key={u.id} style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '4px 10px' }}>
            <Avatar name={u.displayName} speaking={!!s.speaking[u.id]} />
            <span style={{ flex: 1 }}>{u.displayName}{s.speaking[u.id] && <span className="mu-sr-only"> (speaking)</span>}</span>
            {room.prioritySpeakerIds.includes(u.id) && <Star size={14} color="var(--mu-warn)" aria-label="Priority speaker" />}
            {detailed && <input type="range" min={0} max={200} value={s.volumes[u.id] ?? 100} onChange={(e) => s.setVolume(u.id, Number(e.target.value))} aria-label={`Volume for ${u.displayName}`} style={{ width: 70 }} />}
            {s.voice && <IconButton icon={MessageSquareShare} label={`Whisper to ${u.displayName}`} onClick={() => s.setWhisper({ kind: 'user', userId: u.id, label: u.displayName })} />}
          </li>
        ))}
        {members.length === 0 && <li style={{ padding: '6px 10px', fontSize: 12, color: 'var(--mu-text-3)' }}>Empty</li>}
      </ul>
      <footer style={{ display: 'flex', gap: 6, padding: '8px 10px', borderTop: '1px solid var(--mu-line)' }}>
        <Button variant={joined ? 'danger' : 'primary'} disabled={full} style={{ flex: 1, justifyContent: 'center' }} onClick={() => (joined ? s.leaveVoice() : s.joinRoom(room.channelId, room.id))}>
          {joined ? 'Leave' : full ? 'Full' : s.voice ? 'Switch here' : 'Join'}
        </Button>
        <IconButton icon={MessageSquareShare} label="Whisper to this room" disabled={!s.voice} onClick={() => s.setWhisper({ kind: 'room', roomId: room.id, label: room.name })} />
      </footer>
    </section>
  );
}

function VoiceControls({ channelId }: { channelId: string }) {
  const s = useSession();
  if (s.voice?.channelId !== channelId) return null;
  return (
    <div role="toolbar" aria-label="Voice controls" style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center', padding: '8px 12px', borderBottom: '1px solid var(--mu-line)', background: 'var(--mu-bg-0)' }}>
      <Segmented label="Transmit mode" value={s.mode} onChange={s.setMode} options={[{ value: 'push-to-talk', label: 'Push-to-talk' }, { value: 'voice-activation', label: 'Voice activation' }]} />
      <Button icon={Megaphone} aria-pressed={s.broadcasting} variant={s.broadcasting ? 'primary' : undefined} onClick={() => s.setBroadcast(!s.broadcasting)}>Commander broadcast</Button>
      {s.whisper && <Button onClick={() => s.setWhisper(null)}>Whispering to {s.whisper.label} · stop</Button>}
      <span style={{ flex: 1 }} />
      {s.quality && <span className="mu-mono" style={{ fontSize: 11, color: 'var(--mu-text-3)' }}>Opus {s.quality.bitrateKbps} kbps · {s.quality.rttMs} ms · {s.quality.jitterMs} ms jitter · {s.quality.packetLossPct}% loss{s.path ? ` · ${MEDIA_PATH_LABEL[s.path]}` : ''}</span>}
    </div>
  );
}

export function VoiceChannelView({ channel }: { channel: Channel }) {
  const query = useRooms(channel.id);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  return (
    <div className="mu-panel">
      <VoiceControls channelId={channel.id} />
      <div style={{ display: 'flex', justifyContent: 'flex-end', padding: '8px 12px 0' }}>
        <Button icon={Plus} onClick={async () => { await services().voiceDirectory.createTemporaryRoom(channel.id, 'Temporary room'); await qc.invalidateQueries({ queryKey: qk.rooms(channel.id) }); toast('Temporary room created. It closes after 5 minutes empty.'); }}>Temporary room</Button>
      </div>
      <div className="mu-panel-scroll" style={{ padding: 10 }}>
        <QueryState query={query} isEmpty={(r) => r.length === 0} empty={{ title: 'No rooms', body: 'Create a temporary room to start talking.' }}>
          {(rooms) => <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(220px, 1fr))', gap: 8 }}>{rooms.map((r) => <RoomCard key={r.id} room={r} detailed={false} />)}</div>}
        </QueryState>
      </div>
    </div>
  );
}

/** Operations' voice card: the room I'm in (or the one asked for), else the channel's rooms to join. */
export function VoiceRoomPanel({ params }: IDockviewPanelProps<ModuleParams>) {
  const query = useRooms(params.channelId ?? '');
  const voice = useSession((x) => x.voice);
  const roomId = params.roomId ?? (voice?.channelId === params.channelId ? voice?.roomId : undefined);
  return (
    <div className="mu-panel">
      <VoiceControls channelId={params.channelId ?? ''} />
      <div className="mu-panel-scroll" style={{ padding: 10 }}>
        <QueryState query={query}>
          {(rooms) => {
            const r = rooms.find((x) => x.id === roomId);
            if (r) return <RoomCard room={r} detailed />;
            // A room asked for by link that has since closed says so, above the rooms still open.
            const closed = params.roomId ? <StateMessage title="Room closed" body="Temporary rooms close when empty." /> : null;
            if (!rooms.length) return closed ?? <StateMessage title="No rooms" body="Create a temporary room to start talking." />;
            return <>{closed}<div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(220px, 1fr))', gap: 8 }}>{rooms.map((x) => <RoomCard key={x.id} room={x} detailed={false} />)}</div></>;
          }}
        </QueryState>
      </div>
    </div>
  );
}

/** Call surface. Reads the session; never owns it. Media backend is behind MediaService. */
export function CallPanel(props: IDockviewPanelProps<ModuleParams>) {
  const s = useSession();
  const [sharing, setSharing] = useState(false);
  const people = useUsers(s.call?.participantIds ?? []).data ?? [];
  // The way back to the conversation: the call keeps running (the voice bar shows it).
  const community = useUi((x) => x.activeCommunityId);
  const lastText = useShell((x) => x.lastText[community]);
  const backId = s.call?.from ?? lastText;
  const back = useChannel(backId).data;
  if (!s.call) return <StateMessage title="No active call" body="Start a call from a direct message or a voice room. Calls keep running if you close this panel." action={<Button variant="primary" icon={Video} onClick={() => s.startCall('Alpha Squad', ['rook', 'ash'], true)}>Start a test call</Button>} />;
  return (
    <div className="mu-panel" style={{ background: 'var(--mu-bg-0)' }}>
      <header style={{ display: 'flex', gap: 8, alignItems: 'center', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)', fontSize: 12 }}>
        {back && <Button variant="ghost" icon={ArrowLeft} onClick={() => openChannel(back.id)}>Back to #{back.name}</Button>}
        <strong>{s.call.title}</strong><span style={{ color: 'var(--mu-text-3)' }}>{people.length + 1} participants</span><span style={{ flex: 1 }} />
        {s.path && <span className="mu-tag" style={{ color: 'var(--mu-text-3)' }} title="Media path. Peer addresses are never shown.">{MEDIA_PATH_LABEL[s.path]}</span>}
      </header>
      <div className="mu-panel-scroll" style={{ padding: 8, display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gridAutoRows: 'minmax(140px, 1fr)', gap: 6 }}>
        {s.share && <div className="mu-placeholder" style={{ gridColumn: 'span 2' }}>Your share · {s.share.label} · {s.share.result.height}p{s.share.result.fps} · {s.share.result.encoder.codec.toUpperCase()} {s.share.result.encoder.hardware ? 'hardware' : 'software'}{s.share.result.reduced ? ' · reduced by server limit' : ''}</div>}
        <div className="mu-placeholder" style={{ borderColor: s.speaking.kestrel ? 'var(--mu-ok)' : undefined }}>{s.camera ? 'Your camera' : <Avatar name="Kestrel" size={56} />}</div>
        {people.map((u) => <div key={u.id} className="mu-placeholder" style={{ borderColor: s.speaking[u.id] ? 'var(--mu-ok)' : undefined }}><Avatar name={u.displayName} size={56} /><span>{u.displayName}</span></div>)}
      </div>
      <div role="toolbar" aria-label="Call controls" style={{ display: 'flex', justifyContent: 'center', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)', background: 'var(--mu-bg-1)' }}>
        <IconButton icon={s.muted ? MicOff : Mic} label={s.muted ? 'Unmute' : 'Mute'} pressed={s.muted} tone="danger" onClick={s.toggleMute} />
        <IconButton icon={s.camera ? Video : VideoOff} label={s.camera ? 'Stop camera' : 'Start camera'} pressed={s.camera} onClick={() => void s.toggleCamera()} />
        <IconButton icon={Monitor} label={s.share ? 'Stop sharing' : 'Share screen, window or application'} pressed={!!s.share} onClick={() => (s.share ? s.stopShare() : setSharing(true))} />
        <IconButton icon={PictureInPicture2} label="Picture-in-picture" pressed={s.pictureInPicture === 'call'} onClick={() => s.setPip(s.pictureInPicture === 'call' ? null : 'call')} />
        <IconButton icon={PhoneOff} label="Leave call" tone="danger" pressed onClick={() => { s.endCall(); props.api.close(); }} />
      </div>
      <ShareDialog open={sharing} onOpenChange={setSharing} />
    </div>
  );
}
