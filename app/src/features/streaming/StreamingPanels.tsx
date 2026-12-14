import { useEffect, useState } from 'react';
import type { IDockviewPanelProps } from 'dockview-react';
import { Globe, Lock, PictureInPicture2, Maximize2, Radio, Users } from 'lucide-react';
import { replaceCard } from '@/features/workspaces/actions';
import { isShown, liveMode, STREAM_SIDE } from '@/features/workspaces/presets';
import type { LiveStream, StreamProvider } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { services } from '@/services/container';
import { useLive, useUsers } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, Chip, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { ChatView } from '@/features/messaging/ChatView';
import { useChannel } from '@/hooks/queries';

const PROVIDER_LABEL: Record<StreamProvider, string> = { twitch: 'Twitch', youtube: 'YouTube', kick: 'Kick', owncast: 'Owncast', p2p: 'Peer-to-peer', relay: 'Server relay' };

const EMBED_ORIGINS: Partial<Record<StreamProvider, string>> = {
  twitch: 'https://player.twitch.tv',
  youtube: 'https://www.youtube-nocookie.com',
  kick: 'https://player.kick.com',
};

function streamEmbedUrl(stream: LiveStream): string | null {
  if (stream.method !== 'external' || !stream.embedUrl || !URL.canParse(stream.embedUrl)) return null;
  const url = new URL(stream.embedUrl);
  return url.origin === EMBED_ORIGINS[stream.provider] && !url.username && !url.password ? url.href : null;
}

/** Unified player: the provider only changes the embed source and the privacy notice. */
export function StreamPlayer({ stream }: { stream: LiveStream }) {
  const s = useSession();
  const host = useUsers([stream.broadcasterId]).data?.[0];
  const [quality, setQuality] = useState('auto');
  const embedUrl = streamEmbedUrl(stream);
  return (
    <div className="mu-panel" style={{ background: 'var(--mu-bg-0)' }}>
      <div style={{ flex: 1, minHeight: 0, position: 'relative' }}>
        {embedUrl
          ? <iframe title={`${PROVIDER_LABEL[stream.provider]} player: ${stream.title}`} src={embedUrl} sandbox="allow-scripts allow-same-origin" referrerPolicy="strict-origin-when-cross-origin" allow="autoplay; fullscreen" style={{ width: '100%', height: '100%', border: 0 }} />
          : <div className="mu-placeholder" style={{ height: '100%', borderRadius: 0, border: 0 }}>{stream.method === 'p2p' ? 'Peer-to-peer share (media adapter)' : stream.method === 'relay' ? 'Server-relayed video (media adapter)' : 'External player unavailable'}</div>}
        <div style={{ position: 'absolute', left: 10, top: 10, display: 'flex', gap: 6 }}>
          <span className="mu-tag" style={{ background: 'var(--mu-live)', color: '#fff', borderColor: 'transparent', fontWeight: 700 }}>LIVE</span>
          <span className="mu-tag" style={{ background: 'rgb(0 0 0 / .65)', color: '#fff', borderColor: 'transparent' }}>{stream.viewerCount} watching · {PROVIDER_LABEL[stream.provider]}</span>
        </div>
      </div>
      <div style={{ display: 'flex', gap: 10, alignItems: 'center', padding: '10px 12px', background: 'var(--mu-bg-1)', borderTop: '1px solid var(--mu-line)' }}>
        <Avatar name={host?.displayName ?? '?'} size={36} />
        <div style={{ flex: 1, minWidth: 0 }}><div style={{ fontWeight: 600 }}>{stream.title}</div><div style={{ fontSize: 12, color: 'var(--mu-text-2)' }}>{host?.displayName} · {stream.game}</div></div>
        <Segmented label="Quality" value={quality} onChange={setQuality} options={[{ value: 'auto', label: 'Auto' }, { value: '1080p60', label: '1080p60' }, { value: '720p', label: '720p' }, { value: 'audio', label: 'Audio' }]} />
        <IconButton icon={PictureInPicture2} label="Picture-in-picture" pressed={s.pictureInPicture === 'stream'} onClick={() => s.setPip(s.pictureInPicture === 'stream' ? null : 'stream')} />
      </div>
      <p role="note" style={{ margin: 0, display: 'flex', gap: 7, alignItems: 'center', padding: '6px 12px', fontSize: 11.5, color: 'var(--mu-text-2)', background: 'var(--mu-bg-1)', borderTop: '1px solid var(--mu-line)' }}>
        {stream.publicOnProvider ? <><Globe size={14} color="var(--mu-warn)" aria-hidden />Public {PROVIDER_LABEL[stream.provider]} stream. Embedding it here does not make it private.</> : <><Lock size={14} color="var(--mu-ok)" aria-hidden />Visible only to members who can see this channel.</>}
      </p>
    </div>
  );
}

type Side = (typeof STREAM_SIDE)[number];

type Dock = IDockviewPanelProps<ModuleParams>['containerApi'] | undefined;
const sideShown = (dock: Dock): Side => dock?.panels.map((p) => p.api.component).find((c): c is Side => c === 'viewers' || c === 'broadcast') ?? 'stream-chat';

/** Which side card the dock shows now (chat unless Viewers or Go live is open): survives the player being rebuilt. */
function useSideCard(dock: Dock): Side {
  const [side, setSide] = useState(() => sideShown(dock));
  useEffect(() => {
    if (!dock) return;
    const update = () => setSide(sideShown(dock));
    update();
    const subs = [dock.onDidAddPanel(update), dock.onDidRemovePanel(update)];
    return () => subs.forEach((s) => s.dispose());
  }, [dock]);
  return side;
}

/** The stream being watched; with none picked, the streams to pick from (Streaming's empty state). */
export function StreamPlayerPanel({ params, api, containerApi }: IDockviewPanelProps<ModuleParams>) {
  const live = useLive();
  const watching = useSession((s) => s.watchingStreamId);
  const side = useSideCard(containerApi);
  const show = (m: Side) => replaceCard(side === m ? 'stream-chat' : m, STREAM_SIDE);
  // A stream asked for, else the stream of the channel shown, else the one I'm watching.
  const list = live.data ?? [];
  const shown = (params.streamId ? list.find((x) => x.id === params.streamId) : undefined)
    ?? (params.channelId ? list.find((x) => x.channelId === params.channelId) : undefined)
    ?? list.find((x) => x.id === watching);
  // The chat card follows the session's stream: when this card starts showing a stream, make it the
  // watched one. Only on that change, so a stream picked elsewhere afterwards is not undone.
  const shownId = shown?.id;
  useEffect(() => { if (shownId && shownId !== useSession.getState().watchingStreamId) useSession.getState().watch(shownId); }, [shownId]);
  return <QueryState query={live}>{(list) => {
    const st = shown;
    if (!st) return list.length ? <StreamBrowserPanel /> : <StateMessage title="Nobody is live" body="Live broadcasts from your communities appear here." />;
    return (
      <div style={{ height: '100%', position: 'relative' }}>
        <StreamPlayer stream={st} />
        <span style={{ position: 'absolute', right: 8, top: 8, display: 'flex', gap: 4 }}>
          {isShown('broadcast', liveMode()) && <Button icon={Radio} aria-pressed={side === 'broadcast'} onClick={() => show('broadcast')}>Go live</Button>}
          {isShown('viewers', liveMode()) && <Button icon={Users} aria-pressed={side === 'viewers'} onClick={() => show('viewers')}>Viewers</Button>}
          <IconButton icon={Maximize2} label="Theater mode" onClick={() => (api.isGroupActive && api.group.api.isMaximized() ? api.group.api.exitMaximized() : api.group.api.maximize())} />
        </span>
      </div>
    );
  }}</QueryState>;
}

export function StreamBrowserPanel() {
  const live = useLive();
  const watch = useSession((s) => s.watch);
  const [provider, setProvider] = useState<StreamProvider | 'all'>('all');
  return (
    <div className="mu-panel">
      <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap', padding: 8 }}>{(['all', 'twitch', 'youtube', 'kick', 'owncast', 'p2p', 'relay'] as const).map((p) => <Chip key={p} pressed={provider === p} onClick={() => setProvider(p)}>{p === 'all' ? 'All' : PROVIDER_LABEL[p]}</Chip>)}</div>
      <div className="mu-panel-scroll">
        <QueryState query={live}>{(list) => <>{list.filter((s) => provider === 'all' || s.provider === provider).map((s) => <Row key={s.id} title={s.title} sub={`${PROVIDER_LABEL[s.provider]} · ${s.game}`} meta={`${s.viewerCount}`} onClick={() => watch(s.id)} />)}</>}</QueryState>
      </div>
    </div>
  );
}

export function StreamChatPanel() {
  const watching = useSession((s) => s.watchingStreamId);
  const live = useLive().data;
  const channelId = live?.find((s) => s.id === watching)?.channelId ?? 'general';
  const channel = useChannel(channelId);
  return <QueryState query={channel}>{(c) => <ChatView key={c.id} channel={c} />}</QueryState>;
}

export function ViewersPanel() {
  const users = useUsers(['ash', 'dagny', 'ferro', 'sable', 'juno']).data ?? [];
  return <div className="mu-panel mu-panel-scroll"><Section label={`In this community · ${users.length}`}>{users.map((u) => <Row key={u.id} leading={<Avatar name={u.displayName} presence={u.presence} />} title={u.displayName} />)}</Section><Section label="External viewers"><Row title="Viewers on external platforms are counted, not listed" /></Section></div>;
}

/** OBS-friendly broadcast setup for all three methods. */
export function BroadcastPanel() {
  const toast = useUi((s) => s.toast);
  const [method, setMethod] = useState<LiveStream['method']>('external');
  const [provider, setProvider] = useState<StreamProvider>('twitch');
  const [ingest, setIngest] = useState<{ serverUrl: string; streamKey: string } | null>(null);
  const [reveal, setReveal] = useState(false);
  const [live, setLive] = useState(false);
  const load = async (p: StreamProvider) => { setProvider(p); setIngest(await services().streaming.getIngest('vgc-live', p)); };
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: 16, gap: 12 }}>
      <h2 style={{ margin: 0, fontSize: 17 }}>{live ? 'You are live' : 'Go live'}</h2>
      <Segmented label="Method" value={method} onChange={setMethod} options={[{ value: 'external', label: 'External provider' }, { value: 'p2p', label: 'Peer-to-peer' }, { value: 'relay', label: 'Server relay' }]} />
      {method === 'external' && <Segmented label="Provider" value={provider} onChange={(p) => void load(p)} options={(['twitch', 'youtube', 'kick', 'owncast'] as const).map((p) => ({ value: p, label: PROVIDER_LABEL[p] }))} />}
      {method !== 'p2p' && (
        <div style={{ display: 'grid', gap: 8 }}>
          <label style={{ display: 'grid', gap: 4, fontSize: 12 }}>Server URL (OBS › Settings › Stream › Custom)<input className="mu-input mu-mono" readOnly value={ingest?.serverUrl ?? ''} placeholder="Choose a provider" /></label>
          <label style={{ display: 'grid', gap: 4, fontSize: 12 }}>Stream key<span style={{ display: 'flex', gap: 6 }}><input className="mu-input mu-mono" style={{ flex: 1 }} readOnly type={reveal ? 'text' : 'password'} value={ingest?.streamKey ?? ''} /><Button onClick={() => setReveal(!reveal)}>{reveal ? 'Hide' : 'Reveal'}</Button></span></label>
        </div>
      )}
      {method === 'external' && <p role="note" style={{ margin: 0, fontSize: 12, color: 'var(--mu-warn)' }}>Streams on {PROVIDER_LABEL[provider]} are public on that platform, even when shown in a restricted channel.</p>}
      <Button variant="primary" onClick={() => { setLive(!live); toast(live ? 'Broadcast ended.' : 'Live (mock). Real status comes from the provider webhook.'); }}>{live ? 'End broadcast' : 'Start broadcast'}</Button>
    </div>
  );
}
