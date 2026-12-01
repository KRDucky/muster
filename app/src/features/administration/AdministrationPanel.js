import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, Copy } from 'lucide-react';
import { services } from '@/services/container';
import { qk, useApplications, useChannels, useCommunities, useModLog, useRoles, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
/** Permission catalogue. TODO(backend): fetch from the server so new permissions appear without a client release. */
const PERMISSIONS = [
    ['General', [['channels.view', 'View channels'], ['community.manage', 'Manage community'], ['roles.manage', 'Manage roles'], ['channels.manage', 'Manage channels'], ['emotes.manage', 'Manage emotes']]],
    ['Members', [['members.kick', 'Kick members'], ['members.ban', 'Ban members'], ['members.nick', 'Manage nicknames'], ['applications.review', 'Review applications']]],
    ['Voice', [['voice.priority', 'Priority speaker'], ['voice.broadcast', 'Commander broadcast'], ['voice.whisper', 'Whisper'], ['voice.move', 'Move members']]],
];
const TABS = [['members', 'Members'], ['roles', 'Roles & permissions'], ['channels', 'Channels'], ['applications', 'Applications'], ['log', 'Moderation log'], ['templates', 'Templates'], ['danger', 'Ownership & deletion']];
/** One management workspace with a section rail, instead of scattered settings dialogs. */
export function AdministrationPanel() {
    const communityId = useUi((s) => s.activeCommunityId);
    const community = useCommunities().data?.find((c) => c.id === communityId);
    return (_jsxs(Tabs.Root, { defaultValue: "members", orientation: "vertical", className: "mu-panel", style: { flexDirection: 'row' }, children: [_jsxs(Tabs.List, { "aria-label": "Administration sections", style: { width: 200, flex: 'none', borderRight: '1px solid var(--mu-line)', background: 'var(--mu-bg-0)', padding: '8px 0', display: 'flex', flexDirection: 'column' }, children: [_jsx("div", { style: { padding: '4px 12px 10px' }, children: _jsx("strong", { children: community?.name }) }), TABS.map(([v, l]) => _jsx(Tabs.Trigger, { value: v, className: "mu-row", children: l }, v))] }), _jsxs("div", { className: "mu-panel-scroll", children: [_jsx(Tabs.Content, { value: "members", children: _jsx(Members, { communityId: communityId }) }), _jsx(Tabs.Content, { value: "roles", children: _jsx(Roles, { communityId: communityId }) }), _jsx(Tabs.Content, { value: "channels", children: _jsx(Channels, { communityId: communityId }) }), _jsx(Tabs.Content, { value: "applications", children: _jsx(Applications, { communityId: communityId }) }), _jsx(Tabs.Content, { value: "log", children: _jsx(Log, { communityId: communityId }) }), _jsx(Tabs.Content, { value: "templates", children: _jsx(Templates, {}) }), _jsx(Tabs.Content, { value: "danger", children: _jsx(Danger, { name: community?.name ?? '' }) })] })] }));
}
function Members({ communityId }) {
    const [q, setQ] = useState('');
    const users = useUsers(['rook', 'vesper', 'halcyon', 'mako', 'juno', 'tarn', 'ash', 'dagny']);
    const toast = useUi((s) => s.toast);
    return (_jsxs(_Fragment, { children: [_jsx("div", { style: { padding: '10px 14px' }, children: _jsx("input", { className: "mu-input", "aria-label": "Search members", placeholder: "Search by name or nickname", value: q, onChange: (e) => setQ(e.target.value) }) }), _jsx(QueryState, { query: users, children: (list) => _jsx(_Fragment, { children: list.filter((u) => u.displayName.toLowerCase().includes(q.toLowerCase())).map((u) => (_jsx(Row, { leading: _jsx(Avatar, { name: u.displayName, presence: u.presence }), title: u.displayName, sub: u.activity ?? u.presence, trailing: _jsxs(_Fragment, { children: [_jsx(ConfirmDialog, { trigger: _jsx(Button, { variant: "danger", children: "Kick" }), title: `Kick ${u.displayName}?`, body: "They can rejoin with a new invite. This is recorded in the moderation log.", confirmLabel: "Kick member", onConfirm: async () => { await services().administration.kick(communityId, u.id, ''); toast(`${u.displayName} was kicked.`); } }), _jsx(ConfirmDialog, { trigger: _jsx(Button, { variant: "danger", children: "Ban" }), title: `Ban ${u.displayName}?`, body: "They cannot rejoin from any account on this instance.", confirmLabel: "Ban member", requireText: u.displayName, onConfirm: async () => { await services().administration.ban(communityId, u.id, ''); toast(`${u.displayName} was banned.`); } })] }) }, u.id))) }) })] }));
}
function Roles({ communityId }) {
    const query = useRoles(communityId);
    const qc = useQueryClient();
    const [selectedId, setSelectedId] = useState(null);
    const refresh = () => qc.invalidateQueries({ queryKey: qk.roles(communityId) });
    const save = async (r) => { await services().administration.saveRole(r); await refresh(); };
    const move = async (roles, i, d) => { const a = roles.map((r) => r.id); const j = i + d; if (j < 0 || j >= a.length)
        return; [a[i], a[j]] = [a[j], a[i]]; await services().administration.reorderRoles(communityId, a); await refresh(); };
    return (_jsx(QueryState, { query: query, children: (roles) => {
            const role = roles.find((r) => r.id === selectedId) ?? roles[0];
            return (_jsxs("div", { style: { display: 'flex' }, children: [_jsxs("div", { style: { width: 240, borderRight: '1px solid var(--mu-line)' }, children: [_jsx("p", { style: { margin: 0, padding: '8px 12px', fontSize: 11.5, color: 'var(--mu-text-3)' }, children: "Higher roles override lower ones." }), roles.map((r, i) => _jsx(Row, { selected: r.id === role?.id, onClick: () => setSelectedId(r.id), leading: _jsx("span", { style: { width: 10, height: 10, borderRadius: '50%', background: r.color } }), title: r.name, sub: r.groupId ? 'Game-specific' : undefined, trailing: _jsxs(_Fragment, { children: [_jsx(IconButton, { icon: ArrowUp, label: `Move ${r.name} up`, onClick: () => void move(roles, i, -1) }), _jsx(IconButton, { icon: ArrowDown, label: `Move ${r.name} down`, onClick: () => void move(roles, i, 1) })] }) }, r.id))] }), role && _jsxs("div", { style: { flex: 1, padding: '10px 14px' }, children: [_jsxs("div", { style: { display: 'flex', gap: 8, alignItems: 'center' }, children: [_jsx("input", { className: "mu-input", "aria-label": "Role name", defaultValue: role.name, onBlur: (e) => void save({ ...role, name: e.target.value }) }, role.id), _jsx(Button, { icon: Copy, onClick: () => void save({ ...role, id: crypto.randomUUID(), name: `${role.name} (copy)`, memberCount: 0, position: roles.length }), children: "Clone role" })] }), PERMISSIONS.map(([g, items]) => _jsx(Section, { label: g, children: items.map(([id, label]) => {
                                    const has = role.permissions.includes('*') || role.permissions.includes(id);
                                    return (_jsxs("label", { className: "mu-row", style: { cursor: 'pointer' }, children: [_jsx("span", { style: { flex: 1 }, children: label }), _jsx("input", { type: "checkbox", checked: has, disabled: role.permissions.includes('*'), onChange: () => void save({ ...role, permissions: has ? role.permissions.filter((p) => p !== id) : [...role.permissions, id] }) })] }, id));
                                }) }, g))] })] }));
        } }));
}
function Channels({ communityId }) {
    const query = useChannels(communityId);
    const qc = useQueryClient();
    const toggle = async (id, archived) => { await services().administration.archiveChannel(id, archived); await qc.invalidateQueries({ queryKey: qk.channels(communityId) }); await qc.invalidateQueries({ queryKey: qk.channel(id) }); };
    return _jsx(QueryState, { query: query, children: (list) => _jsx(_Fragment, { children: list.map((c) => _jsx(Row, { title: `#${c.name}`, sub: c.archived ? 'Archived' : c.type, trailing: c.archived
                    ? _jsx(Button, { variant: "primary", onClick: () => void toggle(c.id, false), children: "Restore" })
                    : _jsx(ConfirmDialog, { destructive: false, trigger: _jsx(Button, { children: "Archive" }), title: `Archive #${c.name}?`, body: "It becomes read-only and hidden from navigation. You can restore it any time.", confirmLabel: "Archive channel", onConfirm: () => toggle(c.id, true) }) }, c.id)) }) });
}
function Applications({ communityId }) {
    const query = useApplications(communityId);
    const qc = useQueryClient();
    const decide = async (id, d) => { await services().administration.decideApplication(id, d); await qc.invalidateQueries({ queryKey: qk.applications(communityId) }); };
    return _jsx(QueryState, { query: query, isEmpty: (l) => !l.length, empty: { title: 'No applications', body: 'New applications from the questionnaire appear here.' }, children: (list) => _jsx("div", { style: { padding: 12, display: 'grid', gap: 10, gridTemplateColumns: 'repeat(auto-fill, minmax(300px, 1fr))' }, children: list.map((a) => (_jsxs("article", { style: { border: '1px solid var(--mu-line-2)', borderRadius: 5, padding: 12, display: 'grid', gap: 8 }, children: [_jsxs("header", { style: { display: 'flex', gap: 8, alignItems: 'center' }, children: [_jsx(Avatar, { name: a.applicantName, size: 28 }), _jsx("strong", { style: { flex: 1 }, children: a.applicantName }), _jsx("span", { className: "mu-tag", children: a.status })] }), a.answers.map((x) => _jsxs("div", { style: { fontSize: 12 }, children: [_jsx("div", { style: { color: 'var(--mu-text-3)' }, children: x.question }), x.answer] }, x.question)), a.status === 'pending' && _jsxs("div", { style: { display: 'flex', gap: 6 }, children: [_jsx(Button, { variant: "primary", onClick: () => void decide(a.id, 'approved'), children: "Approve" }), _jsx(ConfirmDialog, { trigger: _jsx(Button, { variant: "danger", children: "Deny" }), title: `Deny ${a.applicantName}?`, body: "They are notified and can reapply after 30 days.", confirmLabel: "Deny application", onConfirm: () => decide(a.id, 'denied') })] })] }, a.id))) }) });
}
function Log({ communityId }) {
    const query = useModLog(communityId);
    return _jsx(QueryState, { query: query, children: (list) => _jsx(_Fragment, { children: list.map((e) => _jsx(Row, { title: `${e.action} · ${e.target}`, sub: `${e.moderatorId} · ${e.reason}`, meta: new Date(e.at).toLocaleString() }, e.id)) }) });
}
function Templates() {
    const [url, setUrl] = useState('');
    const [result, setResult] = useState(null);
    return (_jsxs("div", { style: { padding: 14, display: 'grid', gap: 10, maxWidth: 640 }, children: [_jsx("h3", { style: { margin: 0 }, children: "Import a Discord server template" }), _jsx("p", { style: { margin: 0, color: 'var(--mu-text-2)' }, children: "Categories, channels and roles are converted. Messages and members are not imported." }), _jsxs("div", { style: { display: 'flex', gap: 6 }, children: [_jsx("input", { className: "mu-input mu-mono", style: { flex: 1 }, "aria-label": "Template link", placeholder: "https://discord.new/\u2026", value: url, onChange: (e) => setUrl(e.target.value) }), _jsx(Button, { variant: "primary", onClick: async () => { try {
                            const r = await services().administration.importDiscordTemplate(url);
                            setResult(`Imported ${r.categories} categories, ${r.channels} channels and ${r.roles} roles.`);
                        }
                        catch (e) {
                            setResult(e.message);
                        } }, children: "Import" })] }), result && _jsx("p", { role: "status", style: { margin: 0 }, children: result })] }));
}
function Danger({ name }) {
    const toast = useUi((s) => s.toast);
    return (_jsxs("div", { style: { padding: 14, display: 'grid', gap: 12, maxWidth: 640 }, children: [_jsx(ConfirmDialog, { trigger: _jsx(Button, { variant: "danger", children: "Transfer ownership\u2026" }), title: "Transfer ownership?", body: "The new owner gets full control. Only they can transfer it back.", confirmLabel: "Transfer ownership", requireText: name, onConfirm: () => toast('Ownership transfer requested (mock).') }), _jsx(ConfirmDialog, { trigger: _jsx(Button, { variant: "danger", children: "Delete community\u2026" }), title: `Delete ${name}?`, body: "Deletes all groups, channels, documents and history after 7 days. Federated instances are asked to delete their copies.", confirmLabel: "Delete permanently", requireText: name, onConfirm: () => toast('Deletion scheduled in 7 days (mock).') })] }));
}
