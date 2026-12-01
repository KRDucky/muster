import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from 'react';
import { useDirectChannels } from '@/hooks/queries';
import { Avatar, Row } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { ChatView } from './ChatView';
/** Conversation list + the shared ChatView. Collapses to the list only when narrow. */
export function DirectMessagesPanel(props) {
    const query = useDirectChannels();
    const [selected, setSelected] = useState(props.params.channelId ?? 'dm-rook');
    return (_jsx(QueryState, { query: query, children: (dms) => {
            const current = dms.find((c) => c.id === selected) ?? dms[0];
            return (_jsxs("div", { className: "mu-panel", style: { flexDirection: 'row' }, children: [_jsx("nav", { "aria-label": "Conversations", style: { width: 'clamp(160px, 34%, 240px)', borderRight: '1px solid var(--mu-line)', overflow: 'auto' }, children: dms.map((c) => (_jsx(Row, { selected: c.id === current?.id, onClick: () => { setSelected(c.id); props.api.updateParameters({ channelId: c.id }); }, leading: _jsx(Avatar, { name: c.name }), title: c.name, trailing: c.unreadCount ? _jsx("span", { className: "mu-badge", children: c.unreadCount }) : null }, c.id))) }), _jsx("div", { style: { flex: 1, minWidth: 0 }, children: current && _jsx(ChatView, { channel: current }, current.id) })] }));
        } }));
}
