import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { ChevronRight, Star } from 'lucide-react';
import { useChannel, useCommunities, useGroups, useInstances } from '@/hooks/queries';
import { IconButton } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { ChatView } from '@/features/messaging/ChatView';
import { VoiceChannelView } from '@/features/voice/VoicePanels';
import { StreamPlayerPanel } from '@/features/streaming/StreamingPanels';
import { CalendarPanel, AvailabilityPanel } from '@/features/calendar/CalendarPanels';
import { DocumentChannelView } from '@/features/documents/DocumentPanels';
import { AnnouncementView, FormView, ForumView, MediaView, PageView, PollView, TaskListView } from './ChannelViews';
import { CHANNEL_TYPE_META } from './channelTypes';
/** Instance › Community › Group › Category breadcrumb; segments open the switcher / navigator. */
function Breadcrumbs({ channel }) {
    const communities = useCommunities().data ?? [];
    const instances = useInstances().data ?? [];
    const groups = useGroups(channel.communityId ?? '').data ?? [];
    if (!channel.communityId)
        return _jsx("nav", { "aria-label": "Breadcrumb", className: "mu-crumbs", children: "Direct messages" });
    const c = communities.find((x) => x.id === channel.communityId);
    const g = groups.find((x) => x.id === channel.groupId);
    const cat = g?.categories.find((x) => x.id === channel.categoryId);
    const parts = [instances.find((i) => i.id === c?.instanceId)?.host, c?.name, g?.name, cat?.name].filter(Boolean);
    return _jsx("nav", { "aria-label": "Breadcrumb", className: "mu-crumbs", children: parts.map((p, i) => _jsxs("span", { style: { display: 'inline-flex', alignItems: 'center' }, children: [i > 0 && _jsx(ChevronRight, { size: 12, "aria-hidden": true }), _jsx("span", { className: i === 0 ? 'mu-mono' : undefined, children: p })] }, p)) });
}
function ChannelBody({ channel, panel }) {
    if (channel.archived)
        return _jsx(StateMessage, { title: `#${channel.name} is archived`, body: "Moderators can restore it from Administration \u203A Channels." });
    switch (channel.type) {
        case 'text':
        case 'dm':
        case 'group-dm': return _jsx(ChatView, { channel: channel });
        case 'announcement': return _jsx(AnnouncementView, { channel: channel });
        case 'forum': return _jsx(ForumView, { channel: channel });
        case 'voice': return _jsx(VoiceChannelView, { channel: channel });
        case 'stream': return _jsx(StreamPlayerPanel, { ...panel });
        case 'welcome':
        case 'rules':
        case 'blog': return _jsx(PageView, { channel: channel });
        case 'calendar': return _jsx(CalendarPanel, { ...panel });
        case 'scheduling': return _jsx(AvailabilityPanel, {});
        case 'application':
        case 'form': return _jsx(FormView, { channel: channel });
        case 'poll': return _jsx(PollView, { channel: channel });
        case 'media': return _jsx(MediaView, { channel: channel });
        case 'list': return _jsx(TaskListView, { channelId: channel.id });
        case 'documents': return _jsx(DocumentChannelView, { spaceId: channel.id });
    }
}
/** The single "channel" module. Any channel type, any number of instances. */
export function ChannelPanel(props) {
    const query = useChannel(props.params.channelId);
    if (!props.params.channelId)
        return _jsx(StateMessage, { title: "No channel selected", body: "Pick a channel in the Navigator or with Ctrl+K." });
    return (_jsx(QueryState, { query: query, children: (channel) => {
            const meta = CHANNEL_TYPE_META[channel.type];
            return (_jsxs("div", { className: "mu-panel", children: [_jsxs("header", { style: { display: 'flex', alignItems: 'center', gap: 10, padding: '6px 10px 6px 12px', borderBottom: '1px solid var(--mu-line)' }, children: [_jsxs("div", { style: { flex: 1, minWidth: 0 }, children: [_jsx(Breadcrumbs, { channel: channel }), _jsxs("h2", { style: { margin: 0, display: 'flex', alignItems: 'center', gap: 7, fontSize: 14 }, children: [_jsx(meta.icon, { size: 17, "aria-hidden": true }), channel.name, _jsx("span", { className: "mu-tag", style: { color: 'var(--mu-text-2)', fontWeight: 400 }, children: meta.label }), _jsx("span", { style: { fontWeight: 400, fontSize: 12, color: 'var(--mu-text-3)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }, children: channel.topic })] })] }), channel.communityId && _jsx(IconButton, { icon: Star, label: "Add to favorites" })] }), _jsx("div", { style: { flex: 1, minHeight: 0 }, children: _jsx(ChannelBody, { channel: channel, panel: props }) })] }));
        } }));
}
