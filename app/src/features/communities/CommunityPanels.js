import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { useChannels, useCommunities, useGroups, useInstances } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { useWorkspaces } from '@/stores/workspaceStore';
import { Avatar, Button, Chip, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { CHANNEL_TYPE_META } from '@/features/channels/channelTypes';
import { openChannel } from '@/features/workspaces/actions';
/** Communities grouped by the instance that hosts them. */
export function CommunitiesPanel() {
    const communities = useCommunities();
    const instances = useInstances().data ?? [];
    const active = useUi((s) => s.activeCommunityId);
    const select = (id) => {
        useUi.getState().set({ activeCommunityId: id });
        const assigned = useWorkspaces.getState().workspaceForCommunity(id);
        if (assigned)
            useWorkspaces.getState().activate(assigned.id);
    };
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: communities, children: (list) => _jsx(_Fragment, { children: instances.filter((i) => list.some((c) => c.instanceId === i.id)).map((inst) => (_jsx(Section, { label: inst.host, note: `${inst.trust}${inst.latencyMs !== null ? ` · ${inst.latencyMs} ms` : ''}`, children: list.filter((c) => c.instanceId === inst.id).map((c) => _jsx(Row, { selected: c.id === active, onClick: () => select(c.id), leading: _jsx(Avatar, { name: c.name }), title: c.name, sub: `${c.onlineCount} online · ${c.memberCount.toLocaleString()} members · ${c.myRole ?? ''}` }, c.id)) }, inst.id))) }) }) }));
}
/** Groups → categories → channels for one community. Collapsible; not a permanent sidebar. */
export function NavigatorPanel(_props) {
    const communities = useCommunities().data ?? [];
    const active = useUi((s) => s.activeCommunityId);
    const groups = useGroups(active);
    const channels = useChannels(active).data ?? [];
    const [open, setOpen] = useState({});
    const [q, setQ] = useState('');
    return (_jsxs("div", { className: "mu-panel", children: [_jsxs("div", { style: { padding: 8, display: 'grid', gap: 6 }, children: [_jsx("input", { className: "mu-input", "aria-label": "Filter channels", placeholder: "Filter channels", value: q, onChange: (e) => setQ(e.target.value) }), _jsx("div", { style: { display: 'flex', flexWrap: 'wrap', gap: 4 }, children: communities.map((c) => _jsx(Chip, { pressed: c.id === active, onClick: () => useUi.getState().set({ activeCommunityId: c.id }), children: c.name }, c.id)) })] }), _jsx("div", { className: "mu-panel-scroll", children: _jsx(QueryState, { query: groups, children: (gs) => _jsx(_Fragment, { children: gs.map((g) => {
                            const isOpen = q !== '' || (open[g.id] ?? true);
                            return (_jsxs("div", { children: [_jsx(Row, { onClick: () => setOpen({ ...open, [g.id]: !isOpen }), leading: isOpen ? _jsx(ChevronDown, { size: 16, "aria-hidden": true }) : _jsx(ChevronRight, { size: 16, "aria-hidden": true }), title: g.name, sub: g.game ? `Game group · ${g.game}` : 'Community-wide' }), isOpen && g.categories.map((cat) => (_jsxs("div", { children: [_jsx("div", { className: "mu-section-label", style: { paddingLeft: 30 }, children: cat.name }), cat.channelIds.map((id) => channels.find((c) => c.id === id)).filter((c) => c && c.name.includes(q)).map((c) => {
                                                const M = CHANNEL_TYPE_META[c.type];
                                                return (_jsx(Row, { indent: 20, onClick: () => openChannel(c.id), leading: _jsx(M.icon, { size: 16, "aria-label": M.label }), title: c.name, trailing: c.mentionCount ? _jsx("span", { className: "mu-badge", "data-tone": "accent", children: "@" }) : c.unreadCount ? _jsx("span", { className: "mu-badge", children: c.unreadCount }) : null }, c.id));
                                            })] }, cat.id)))] }, g.id));
                        }) }) }) }), _jsx("div", { style: { padding: 8, borderTop: '1px solid var(--mu-line)' }, children: _jsx(Button, { style: { width: '100%', justifyContent: 'center' }, onClick: () => openChannel('general', { newTab: true }), children: "Open #general in a new tab" }) })] }));
}
