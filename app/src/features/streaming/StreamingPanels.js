import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from 'react';
import { Globe, Lock, PictureInPicture2, Maximize2 } from 'lucide-react';
import { services } from '@/services/container';
import { useLive, useUsers } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, Chip, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { ChatView } from '@/features/messaging/ChatView';
import { useChannel } from '@/hooks/queries';
const PROVIDER_LABEL = { twitch: 'Twitch', youtube: 'YouTube', kick: 'Kick', owncast: 'Owncast', p2p: 'Peer-to-peer', relay: 'Server relay' };
/** Unified player: the provider only changes the embed source and the privacy notice. */
export function StreamPlayer({ stream }) {
    const s = useSession();
    const host = useUsers([stream.broadcasterId]).data?.[0];
    const [quality, setQuality] = useState('auto');
    return (_jsxs("div", { className: "mu-panel", style: { background: 'var(--mu-bg-0)' }, children: [_jsxs("div", { style: { flex: 1, minHeight: 0, position: 'relative' }, children: [stream.method === 'external' && stream.embedUrl
                        ? _jsx("iframe", { title: `${PROVIDER_LABEL[stream.provider]} player: ${stream.title}`, src: stream.embedUrl, allow: "autoplay; fullscreen", style: { width: '100%', height: '100%', border: 0 } })
                        : _jsx("div", { className: "mu-placeholder", style: { height: '100%', borderRadius: 0, border: 0 }, children: stream.method === 'p2p' ? 'Peer-to-peer share (media adapter)' : 'Server-relayed video (media adapter)' }), _jsxs("div", { style: { position: 'absolute', left: 10, top: 10, display: 'flex', gap: 6 }, children: [_jsx("span", { className: "mu-tag", style: { background: 'var(--mu-live)', color: '#fff', borderColor: 'transparent', fontWeight: 700 }, children: "LIVE" }), _jsxs("span", { className: "mu-tag", style: { background: 'rgb(0 0 0 / .65)', color: '#fff', borderColor: 'transparent' }, children: [stream.viewerCount, " watching \u00B7 ", PROVIDER_LABEL[stream.provider]] })] })] }), _jsxs("div", { style: { display: 'flex', gap: 10, alignItems: 'center', padding: '10px 12px', background: 'var(--mu-bg-1)', borderTop: '1px solid var(--mu-line)' }, children: [_jsx(Avatar, { name: host?.displayName ?? '?', size: 36 }), _jsxs("div", { style: { flex: 1, minWidth: 0 }, children: [_jsx("div", { style: { fontWeight: 600 }, children: stream.title }), _jsxs("div", { style: { fontSize: 12, color: 'var(--mu-text-2)' }, children: [host?.displayName, " \u00B7 ", stream.game] })] }), _jsx(Segmented, { label: "Quality", value: quality, onChange: setQuality, options: [{ value: 'auto', label: 'Auto' }, { value: '1080p60', label: '1080p60' }, { value: '720p', label: '720p' }, { value: 'audio', label: 'Audio' }] }), _jsx(IconButton, { icon: PictureInPicture2, label: "Picture-in-picture", pressed: s.pictureInPicture === 'stream', onClick: () => s.setPip(s.pictureInPicture === 'stream' ? null : 'stream') })] }), _jsx("p", { role: "note", style: { margin: 0, display: 'flex', gap: 7, alignItems: 'center', padding: '6px 12px', fontSize: 11.5, color: 'var(--mu-text-2)', background: 'var(--mu-bg-1)', borderTop: '1px solid var(--mu-line)' }, children: stream.publicOnProvider ? _jsxs(_Fragment, { children: [_jsx(Globe, { size: 14, color: "var(--mu-warn)", "aria-hidden": true }), "Public ", PROVIDER_LABEL[stream.provider], " stream. Embedding it here does not make it private."] }) : _jsxs(_Fragment, { children: [_jsx(Lock, { size: 14, color: "var(--mu-ok)", "aria-hidden": true }), "Visible only to members who can see this channel."] }) })] }));
}
export function StreamPlayerPanel({ params, api }) {
    const live = useLive();
    const watching = useSession((s) => s.watchingStreamId);
    return _jsx(QueryState, { query: live, children: (list) => { const st = list.find((x) => x.id === (params.streamId ?? watching)) ?? list[0]; return st ? _jsxs("div", { style: { height: '100%', position: 'relative' }, children: [_jsx(StreamPlayer, { stream: st }), _jsx("span", { style: { position: 'absolute', right: 8, top: 8 }, children: _jsx(IconButton, { icon: Maximize2, label: "Theater mode", onClick: () => (api.isGroupActive && api.group.api.isMaximized() ? api.group.api.exitMaximized() : api.group.api.maximize()) }) })] }) : _jsx(StateMessage, { title: "Nobody is live", body: "Live broadcasts from your communities appear here." }); } });
}
export function StreamBrowserPanel() {
    const live = useLive();
    const watch = useSession((s) => s.watch);
    const [provider, setProvider] = useState('all');
    return (_jsxs("div", { className: "mu-panel", children: [_jsx("div", { style: { display: 'flex', gap: 4, flexWrap: 'wrap', padding: 8 }, children: ['all', 'twitch', 'youtube', 'kick', 'owncast', 'p2p', 'relay'].map((p) => _jsx(Chip, { pressed: provider === p, onClick: () => setProvider(p), children: p === 'all' ? 'All' : PROVIDER_LABEL[p] }, p)) }), _jsx("div", { className: "mu-panel-scroll", children: _jsx(QueryState, { query: live, children: (list) => _jsx(_Fragment, { children: list.filter((s) => provider === 'all' || s.provider === provider).map((s) => _jsx(Row, { title: s.title, sub: `${PROVIDER_LABEL[s.provider]} · ${s.game}`, meta: `${s.viewerCount}`, onClick: () => watch(s.id) }, s.id)) }) }) })] }));
}
export function StreamChatPanel() {
    const watching = useSession((s) => s.watchingStreamId);
    const live = useLive().data;
    const channelId = live?.find((s) => s.id === watching)?.channelId ?? 'general';
    const channel = useChannel(channelId);
    return _jsx(QueryState, { query: channel, children: (c) => _jsx(ChatView, { channel: c }) });
}
export function ViewersPanel() {
    const users = useUsers(['ash', 'dagny', 'ferro', 'sable', 'juno']).data ?? [];
    return _jsxs("div", { className: "mu-panel mu-panel-scroll", children: [_jsx(Section, { label: `In this community · ${users.length}`, children: users.map((u) => _jsx(Row, { leading: _jsx(Avatar, { name: u.displayName, presence: u.presence }), title: u.displayName }, u.id)) }), _jsx(Section, { label: "External viewers", children: _jsx(Row, { title: "Viewers on external platforms are counted, not listed" }) })] });
}
/** OBS-friendly broadcast setup for all three methods. */
export function BroadcastPanel() {
    const toast = useUi((s) => s.toast);
    const [method, setMethod] = useState('external');
    const [provider, setProvider] = useState('twitch');
    const [ingest, setIngest] = useState(null);
    const [reveal, setReveal] = useState(false);
    const [live, setLive] = useState(false);
    const load = async (p) => { setProvider(p); setIngest(await services().streaming.getIngest('vgc-live', p)); };
    return (_jsxs("div", { className: "mu-panel mu-panel-scroll", style: { padding: 16, gap: 12 }, children: [_jsx("h2", { style: { margin: 0, fontSize: 17 }, children: live ? 'You are live' : 'Go live' }), _jsx(Segmented, { label: "Method", value: method, onChange: setMethod, options: [{ value: 'external', label: 'External provider' }, { value: 'p2p', label: 'Peer-to-peer' }, { value: 'relay', label: 'Server relay' }] }), method === 'external' && _jsx(Segmented, { label: "Provider", value: provider, onChange: (p) => void load(p), options: ['twitch', 'youtube', 'kick', 'owncast'].map((p) => ({ value: p, label: PROVIDER_LABEL[p] })) }), method !== 'p2p' && (_jsxs("div", { style: { display: 'grid', gap: 8 }, children: [_jsxs("label", { style: { display: 'grid', gap: 4, fontSize: 12 }, children: ["Server URL (OBS \u203A Settings \u203A Stream \u203A Custom)", _jsx("input", { className: "mu-input mu-mono", readOnly: true, value: ingest?.serverUrl ?? '', placeholder: "Choose a provider" })] }), _jsxs("label", { style: { display: 'grid', gap: 4, fontSize: 12 }, children: ["Stream key", _jsxs("span", { style: { display: 'flex', gap: 6 }, children: [_jsx("input", { className: "mu-input mu-mono", style: { flex: 1 }, readOnly: true, type: reveal ? 'text' : 'password', value: ingest?.streamKey ?? '' }), _jsx(Button, { onClick: () => setReveal(!reveal), children: reveal ? 'Hide' : 'Reveal' })] })] })] })), method === 'external' && _jsxs("p", { role: "note", style: { margin: 0, fontSize: 12, color: 'var(--mu-warn)' }, children: ["Streams on ", PROVIDER_LABEL[provider], " are public on that platform, even when shown in a restricted channel."] }), _jsx(Button, { variant: "primary", onClick: () => { setLive(!live); toast(live ? 'Broadcast ended.' : 'Live (mock). Real status comes from the provider webhook.'); }, children: live ? 'End broadcast' : 'Start broadcast' })] }));
}
