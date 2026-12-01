import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useMemo, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Bold, Code, Forward, Italic, Paperclip, Pencil, Pin, Reply, Search, SmilePlus, Trash2, X } from 'lucide-react';
import { services } from '@/services/container';
import { qk, useMe, useMessages, useUsers } from '@/hooks/queries';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { mentionsMe, renderMessage } from './markup';
import { useDraft } from './useDraft';
const EMOTES = new Set(['o7', 'gg', 'pog', 'hullc', 'salute']);
const time = (iso) => new Date(iso).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
/** Text channels, DMs and group DMs. One implementation, any number of panel instances. */
export function ChatView({ channel }) {
    const query = useMessages(channel.id);
    const me = useMe().data;
    const authorIds = useMemo(() => [...new Set(query.data?.items.map((m) => m.authorId) ?? [])], [query.data]);
    const users = useUsers(authorIds).data ?? [];
    const nameOf = (id) => users.find((u) => u.id === id)?.displayName ?? id;
    const compact = useSettings((s) => s.compactConversations);
    const toast = useUi((s) => s.toast);
    const qc = useQueryClient();
    const [draft, setDraft] = useDraft(channel.id);
    const [replyTo, setReplyTo] = useState(null);
    const [editing, setEditing] = useState(null);
    const [q, setQ] = useState(null);
    const refresh = () => qc.invalidateQueries({ queryKey: qk.messages(channel.id) });
    const submit = async () => {
        const body = draft.trim();
        if (!body)
            return;
        try {
            if (editing)
                await services().messaging.edit(editing.id, body);
            else
                await services().messaging.send(channel.id, body, { replyToId: replyTo?.id, markup: /\[\/?\w+\]/.test(body) ? 'bbcode' : 'markdown' });
            setDraft('');
            setReplyTo(null);
            setEditing(null);
            refresh();
        }
        catch (e) {
            toast(e.message);
        }
    };
    const onKey = (e) => {
        if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            void submit();
        }
        if (e.key === 'Escape') {
            setEditing(null);
            setReplyTo(null);
        }
    };
    const wrap = (token) => setDraft(`${draft}${draft && !draft.endsWith(' ') ? ' ' : ''}${token}text${token}`);
    return (_jsxs("div", { className: "mu-panel", children: [q !== null && (_jsxs("div", { style: { display: 'flex', gap: 6, alignItems: 'center', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }, children: [_jsx(Search, { size: 15, "aria-hidden": true }), _jsx("input", { autoFocus: true, "aria-label": "Search messages", className: "mu-input", style: { flex: 1, border: 0 }, value: q, onChange: (e) => setQ(e.target.value), placeholder: "Search this conversation" }), _jsx(IconButton, { icon: X, label: "Close search", onClick: () => setQ(null) })] })), _jsx("div", { className: "mu-panel-scroll", style: { display: 'flex', flexDirection: 'column-reverse' }, role: "log", "aria-live": "polite", "aria-label": `Messages in ${channel.name}`, children: _jsx(QueryState, { query: query, isEmpty: (d) => d.items.length === 0, empty: { title: 'No messages yet', body: `Start the conversation in ${channel.type === 'text' ? '#' : ''}${channel.name}.` }, children: (data) => (_jsx("div", { style: { padding: '8px 0' }, children: data.items.filter((m) => !q || m.body.toLowerCase().includes(q.toLowerCase())).map((m, i, arr) => {
                            const prev = arr[i - 1];
                            const head = !compact && (!prev || prev.authorId !== m.authorId || !!m.replyToId);
                            const reply = m.replyToId ? data.items.find((x) => x.id === m.replyToId) : undefined;
                            const mention = me ? mentionsMe(m.body, me.handle) : false;
                            return (_jsxs("article", { className: "mu-msg", "data-mention": mention, style: { padding: `${head ? 8 : 1}px 14px 2px`, display: 'flex', gap: 10, background: mention ? 'var(--mu-mention)' : undefined, position: 'relative' }, children: [!compact && _jsx("div", { style: { width: 32, flex: 'none' }, children: head && _jsx(Avatar, { name: nameOf(m.authorId), size: 32 }) }), _jsxs("div", { style: { flex: 1, minWidth: 0 }, children: [reply && _jsxs("div", { style: { fontSize: 11.5, color: 'var(--mu-text-3)' }, children: [_jsx(Forward, { size: 12, "aria-hidden": true }), " ", _jsx("b", { children: nameOf(reply.authorId) }), " ", reply.body.slice(0, 80)] }), head && _jsxs("div", { style: { display: 'flex', gap: 7, alignItems: 'baseline' }, children: [_jsx("b", { style: { fontWeight: 600 }, children: nameOf(m.authorId) }), _jsx("time", { className: "mu-mono", style: { fontSize: 11, color: 'var(--mu-text-3)' }, dateTime: m.createdAt, children: time(m.createdAt) }), m.pinned && _jsx(Pin, { size: 12, "aria-label": "Pinned" })] }), _jsxs("div", { style: { fontSize: compact ? 13 : 13.5, overflowWrap: 'anywhere' }, children: [compact && _jsxs(_Fragment, { children: [_jsx("time", { className: "mu-mono", style: { fontSize: 11, color: 'var(--mu-text-3)', marginRight: 6 }, children: time(m.createdAt) }), _jsx("b", { style: { marginRight: 6 }, children: nameOf(m.authorId) })] }), _jsx("span", { dangerouslySetInnerHTML: { __html: renderMessage(m.body, m.markup, { meHandle: me?.handle ?? '', emotes: EMOTES }) } }), m.editedAt && _jsx("span", { style: { fontSize: 10.5, color: 'var(--mu-text-3)' }, children: " (edited)" })] }), m.reactions.length > 0 && (_jsx("div", { style: { display: 'flex', gap: 4, marginTop: 4 }, children: m.reactions.map((r) => _jsxs("button", { type: "button", className: "mu-chip", "aria-pressed": r.byMe, onClick: () => services().messaging.toggleReaction(m.id, r.emoji).then(refresh), children: [r.emoji, " ", r.count] }, r.emoji)) })), m.threadReplyCount > 0 && _jsxs("button", { type: "button", className: "mu-btn", "data-variant": "ghost", style: { color: 'var(--mu-accent)', padding: 0 }, children: [m.threadReplyCount, " replies"] })] }), _jsxs("div", { className: "mu-msg-tools", role: "toolbar", "aria-label": "Message actions", children: [_jsx(IconButton, { icon: SmilePlus, label: "React", onClick: () => services().messaging.toggleReaction(m.id, '👍').then(refresh) }), _jsx(IconButton, { icon: Reply, label: "Reply", onClick: () => setReplyTo(m) }), _jsx(IconButton, { icon: Pin, label: m.pinned ? 'Unpin' : 'Pin', onClick: () => services().messaging.setPinned(m.id, !m.pinned).then(refresh) }), m.authorId === me?.id && _jsx(IconButton, { icon: Pencil, label: "Edit", onClick: () => { setEditing(m); setDraft(m.body); } }), m.authorId === me?.id && _jsx(IconButton, { icon: Trash2, label: "Delete", onClick: () => { if (window.confirm('Delete this message for everyone?'))
                                                    void services().messaging.remove(m.id).then(refresh); } })] })] }, m.id));
                        }) })) }) }), _jsx("div", { style: { padding: '0 10px 10px' }, children: _jsxs("div", { style: { border: '1px solid var(--mu-line-2)', borderRadius: 5, background: 'var(--mu-bg-0)' }, children: [(replyTo || editing) && (_jsxs("div", { style: { display: 'flex', gap: 6, alignItems: 'center', padding: '5px 8px', borderBottom: '1px solid var(--mu-line)', fontSize: 12, color: 'var(--mu-text-2)' }, children: [_jsx("span", { style: { flex: 1 }, children: editing ? 'Editing message · Esc to cancel' : `Replying to ${nameOf(replyTo.authorId)}` }), _jsx(IconButton, { icon: X, label: "Cancel", onClick: () => { setEditing(null); setReplyTo(null); setDraft(''); } })] })), _jsx("textarea", { "aria-label": `Message ${channel.name}`, placeholder: `Message ${channel.type === 'text' ? '#' : ''}${channel.name}`, rows: 2, value: draft, onChange: (e) => setDraft(e.target.value), onKeyDown: onKey, style: { width: '100%', resize: 'none', border: 0, background: 'transparent', outline: 'none', padding: '8px 10px 2px' } }), _jsxs("div", { style: { display: 'flex', alignItems: 'center', gap: 2, padding: '2px 4px 4px' }, children: [_jsx(IconButton, { icon: Bold, label: "Bold", onClick: () => wrap('**') }), _jsx(IconButton, { icon: Italic, label: "Italic", onClick: () => wrap('_') }), _jsx(IconButton, { icon: Code, label: "Inline code", onClick: () => wrap('`') }), _jsx(IconButton, { icon: Paperclip, label: "Attach file", onClick: () => toast('File upload goes through the attachment service (not mocked yet).') }), _jsx(IconButton, { icon: Search, label: "Search messages", onClick: () => setQ(q === null ? '' : null) }), _jsx("span", { style: { flex: 1, fontSize: 10.5, color: 'var(--mu-text-3)', paddingLeft: 6 }, children: draft ? 'Draft saved · Shift+Enter for a new line' : 'Markdown and BBCode supported' }), _jsx(Button, { variant: "primary", disabled: !draft.trim(), onClick: () => void submit(), children: "Send" })] })] }) })] }));
}
