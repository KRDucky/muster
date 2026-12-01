import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useQueryClient } from '@tanstack/react-query';
import { AtSign, Bell, CalendarDays, FileText, ListTodo, MessageSquare, Radio, UserPlus, Mail, BadgeCheck, Megaphone, Phone, Play } from 'lucide-react';
import { services } from '@/services/container';
import { qk, useChannels, useCommunities, useDirectChannels, useEvents, useLive, useNotifications, useRooms, useUsers } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { TaskListView } from '@/features/channels/ChannelViews';
import { openChannel, openModule } from '@/features/workspaces/actions';
/** Overview widgets. Each respects the Overview scope (all communities or one). */
const inScope = (communityId) => { const s = useUi.getState().overviewScope; return s === 'all' || communityId === null || communityId === s; };
const useScope = () => useUi((s) => s.overviewScope);
const KIND_ICON = { mention: AtSign, dm: MessageSquare, event: CalendarDays, 'event-invite': CalendarDays, approval: BadgeCheck, announcement: Megaphone, live: Radio, document: FileText, task: ListTodo, 'friend-request': UserPlus, 'community-invite': Mail };
function openTarget(n) {
    if (n.target.channelId)
        openChannel(n.target.channelId);
    else if (n.target.eventId) {
        useUi.getState().set({ selectedEventId: n.target.eventId });
        openModule('event-details');
    }
    else if (n.target.streamId) {
        useSession.getState().watch(n.target.streamId);
        openModule('stream-player');
    }
    else if (n.target.documentId) {
        useUi.getState().set({ selectedDocumentId: n.target.documentId });
        openModule('document-editor');
    }
}
export function NotificationsPanel({ kinds, title = 'Notifications' }) {
    const query = useNotifications();
    const qc = useQueryClient();
    const refresh = () => qc.invalidateQueries({ queryKey: qk.notifications });
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: query, isEmpty: (l) => !l.filter((n) => !kinds || kinds.includes(n.kind)).length, empty: { title: 'All caught up', body: 'New activity across your communities lands here.' }, children: (list) => {
                const items = list.filter((n) => (!kinds || kinds.includes(n.kind)) && !n.snoozedUntil);
                const byKind = [...new Set(items.map((n) => n.kind))];
                return _jsx(_Fragment, { children: byKind.map((k) => _jsx(Section, { label: title === 'Notifications' ? k : title, children: items.filter((n) => n.kind === k).map((n) => {
                            const Icon = KIND_ICON[n.kind];
                            return (_jsx(Row, { onClick: () => { void services().notifications.markRead([n.id], true).then(refresh); openTarget(n); }, selected: !n.read, leading: _jsx(Icon, { size: 18, "aria-hidden": true, color: n.read ? 'var(--mu-text-3)' : 'var(--mu-accent)' }), title: n.title, sub: n.body, meta: new Date(n.createdAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }), trailing: _jsx(IconButton, { icon: Bell, label: "Snooze for 1 hour", onClick: () => void services().notifications.snooze(n.id, new Date(Date.now() + 36e5).toISOString()).then(refresh) }) }, n.id));
                        }) }, k)) });
            } }) }));
}
export const ActivityPanel = () => _jsx(NotificationsPanel, { title: "Recent activity", kinds: ['document', 'announcement', 'live', 'approval'] });
export const InvitationsPanel = () => _jsx(NotificationsPanel, { title: "Invitations", kinds: ['community-invite', 'event-invite', 'friend-request'] });
export const AnnouncementsWidget = () => _jsx(NotificationsPanel, { title: "Important", kinds: ['announcement'] });
export const MyTasksPanel = () => _jsx(TaskListView, { channelId: null });
export function UnreadPanel() {
    useScope();
    const dms = useDirectChannels();
    const communities = useCommunities().data ?? [];
    return (_jsxs("div", { className: "mu-panel mu-panel-scroll", children: [_jsx(QueryState, { query: dms, children: (list) => _jsx(Section, { label: "Direct", children: list.filter((c) => c.unreadCount).map((c) => _jsx(Row, { title: c.name, trailing: _jsx("span", { className: "mu-badge", children: c.unreadCount }), onClick: () => openChannel(c.id) }, c.id)) }) }), communities.filter((c) => inScope(c.id)).map((c) => _jsx(UnreadForCommunity, { communityId: c.id, name: c.name }, c.id))] }));
}
function UnreadForCommunity({ communityId, name }) {
    const channels = useChannels(communityId).data;
    const list = (channels ?? []).filter((c) => c.unreadCount > 0);
    if (!list.length)
        return null;
    return _jsx(Section, { label: name, children: list.map((c) => _jsx(Row, { title: `#${c.name}`, onClick: () => openChannel(c.id), trailing: _jsx("span", { className: "mu-badge", "data-tone": c.mentionCount ? 'accent' : undefined, children: c.mentionCount ? '@' : c.unreadCount }) }, c.id)) });
}
export function UpcomingEventsPanel() {
    useScope();
    const query = useEvents();
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: query, children: (evs) => _jsx(Section, { label: "Next 3 weeks", children: evs.filter((e) => inScope(e.communityId)).sort((a, b) => a.start.localeCompare(b.start)).map((e) => (_jsx(Row, { onClick: () => { useUi.getState().set({ selectedEventId: e.id }); openModule('event-details'); }, leading: _jsx(CalendarDays, { size: 18, "aria-hidden": true }), title: e.title, sub: `${new Date(e.start).toLocaleString([], { weekday: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })} · ${e.calendar}`, meta: e.participantLimit ? `${e.goingCount}/${e.participantLimit}` : `${e.goingCount} going`, trailing: e.myRsvp ? _jsx("span", { className: "mu-tag", style: { color: e.myRsvp === 'going' ? 'var(--mu-ok)' : 'var(--mu-warn)' }, children: e.myRsvp }) : null }, e.id))) }) }) }));
}
export function ActiveVoicePanel() {
    const voiceChannels = ['fleet-comms', 'dive-squad', 'lounge', 'blk-voice'];
    return _jsx("div", { className: "mu-panel mu-panel-scroll", children: voiceChannels.map((id) => _jsx(ActiveRooms, { channelId: id }, id)) });
}
function ActiveRooms({ channelId }) {
    const rooms = useRooms(channelId).data ?? [];
    const s = useSession();
    return _jsx(_Fragment, { children: rooms.filter((r) => r.participantIds.length).map((r) => (_jsx(Row, { title: r.name, sub: channelId, leading: _jsx(RoomAvatars, { ids: r.participantIds }), trailing: s.voice?.roomId === r.id ? _jsx(Button, { variant: "danger", onClick: () => void s.leaveVoice(), children: "Leave" }) : _jsx(Button, { variant: "primary", onClick: () => void s.joinRoom(channelId, r.id), children: "Join" }) }, r.id))) });
}
function RoomAvatars({ ids }) {
    const users = useUsers(ids).data ?? [];
    const speaking = useSession((s) => s.speaking);
    return _jsx("span", { style: { display: 'flex' }, children: users.slice(0, 4).map((u) => _jsx(Avatar, { name: u.displayName, size: 20, speaking: !!speaking[u.id] }, u.id)) });
}
export function LiveNowPanel() {
    useScope();
    const query = useLive();
    const watch = useSession((s) => s.watch);
    return _jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: query, children: (list) => _jsx(Section, { label: "Live now", children: list.filter((s) => inScope(s.communityId)).map((s) => _jsx(Row, { title: s.title, sub: `${s.game} · ${s.provider}`, meta: `${s.viewerCount}`, trailing: _jsx(IconButton, { icon: Play, label: `Watch ${s.title}`, onClick: () => { watch(s.id); openModule('stream-player'); } }) }, s.id)) }) }) });
}
export function FriendsPanel() {
    const users = useUsers(['rook', 'vesper', 'mako', 'wren', 'pike', 'halcyon', 'nyx', 'juno']);
    const startCall = useSession((s) => s.startCall);
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: users, children: (list) => _jsx(Section, { label: `Online · ${list.filter((u) => u.presence !== 'offline').length}`, children: list.map((u) => (_jsx(Row, { leading: _jsx(Avatar, { name: u.displayName, presence: u.presence }), title: u.displayName, sub: u.activity ?? u.presence, trailing: _jsxs(_Fragment, { children: [_jsx(IconButton, { icon: MessageSquare, label: `Message ${u.displayName}`, onClick: () => openModule('direct-messages') }), _jsx(IconButton, { icon: Phone, label: `Call ${u.displayName}`, onClick: () => { void startCall(u.displayName, [u.id], false); openModule('call'); } })] }) }, u.id))) }) }) }));
}
export function MembersPanel() {
    const voice = useSession((s) => s.voice);
    const users = useUsers(['rook', 'juno', 'vesper', 'kestrel', 'ash', 'dagny', 'mako', 'tarn', 'sable']);
    return _jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: users, children: (list) => _jsxs(_Fragment, { children: [voice && _jsx(Section, { label: "Your squad", children: list.slice(0, 3).map((u) => _jsx(Row, { leading: _jsx(Avatar, { name: u.displayName }), title: u.displayName }, u.id)) }), _jsx(Section, { label: "Online", children: list.map((u) => _jsx(Row, { leading: _jsx(Avatar, { name: u.displayName, presence: u.presence }), title: u.displayName, sub: u.activity ?? '' }, u.id)) })] }) }) });
}
