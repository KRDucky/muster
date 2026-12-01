import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Check, CheckSquare, Pin, Square, Upload } from 'lucide-react';
import MarkdownIt from 'markdown-it';
import DOMPurify from 'dompurify';
import { services } from '@/services/container';
import { qk, useDocContent, useForm, useMessages, usePolls, useTasks, useThreads, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, Chip, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
/** Purpose-built, non-chat channel views. Each takes the channel and reads via query hooks. */
const md = new MarkdownIt({ html: false, linkify: true });
const Prose = ({ markdown }) => _jsx("article", { className: "mu-prose", dangerouslySetInnerHTML: { __html: DOMPurify.sanitize(md.render(markdown)) } });
export function AnnouncementView({ channel }) {
    const query = useMessages(channel.id);
    const qc = useQueryClient();
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", style: { padding: 12, gap: 10 }, children: _jsx(QueryState, { query: query, isEmpty: (d) => !d.items.length, empty: { title: 'No announcements', body: 'Officers post here; everyone acknowledges.' }, children: (d) => _jsx(_Fragment, { children: d.items.map((m) => {
                    const ack = m.reactions.find((r) => r.emoji === '✓');
                    return (_jsxs("article", { style: { border: '1px solid var(--mu-line)', borderRadius: 5, padding: '12px 14px', maxWidth: 760 }, children: [_jsx("div", { style: { fontSize: 11, color: 'var(--mu-text-3)' }, children: new Date(m.createdAt).toLocaleString() }), _jsx(Prose, { markdown: m.body }), _jsxs("div", { style: { display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--mu-text-3)' }, children: [_jsxs("span", { style: { flex: 1 }, children: [ack?.count ?? 0, " members acknowledged"] }), _jsx(Button, { icon: Check, variant: ack?.byMe ? undefined : 'primary', onClick: () => services().messaging.toggleReaction(m.id, '✓').then(() => qc.invalidateQueries({ queryKey: qk.messages(channel.id) })), children: ack?.byMe ? 'Acknowledged' : 'Acknowledge' })] })] }, m.id));
                }) }) }) }));
}
/** Welcome, rules and blog channels render a document owned by the channel. */
export function PageView({ channel }) {
    const query = useDocContent(channel.id);
    const [accepted, setAccepted] = useState(false);
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", style: { padding: '18px 22px' }, children: _jsx(QueryState, { query: query, isEmpty: (c) => !c.markdown, empty: { title: 'Nothing here yet', body: 'Moderators can write this page in the document editor.' }, children: (c) => _jsxs("div", { style: { maxWidth: 760 }, children: [channel.type === 'welcome' && _jsx("div", { className: "mu-placeholder", style: { height: 110, marginBottom: 14 }, children: "community banner" }), _jsx(Prose, { markdown: c.markdown }), channel.type === 'rules' && _jsx(Button, { variant: accepted ? undefined : 'primary', icon: accepted ? Check : undefined, onClick: () => setAccepted(true), children: accepted ? 'Rules accepted' : 'I have read and accept the rules' })] }) }) }));
}
export function MediaView({ channel }) {
    const query = useMessages(channel.id);
    const [kind, setKind] = useState('all');
    const toast = useUi((s) => s.toast);
    return (_jsxs("div", { className: "mu-panel", children: [_jsxs("div", { style: { display: 'flex', gap: 6, padding: 8, borderBottom: '1px solid var(--mu-line)' }, children: [_jsx(Segmented, { label: "Media type", value: kind, onChange: setKind, options: [{ value: 'all', label: 'All' }, { value: 'image', label: 'Images' }, { value: 'video', label: 'Videos' }] }), _jsx("span", { style: { flex: 1 } }), _jsx(Button, { icon: Upload, onClick: () => toast('Uploads go through the attachment service (not mocked yet).'), children: "Upload" })] }), _jsx("div", { className: "mu-panel-scroll", style: { padding: 12 }, children: _jsx(QueryState, { query: query, children: (d) => _jsx("div", { style: { display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(170px, 1fr))', gap: 10 }, children: d.items.flatMap((m) => m.attachments).filter((a) => kind === 'all' || a.kind === kind).map((a) => _jsxs("figure", { style: { margin: 0 }, children: [_jsx("div", { className: "mu-placeholder", style: { aspectRatio: '4/3' }, children: a.kind }), _jsx("figcaption", { style: { fontSize: 12, marginTop: 4 }, children: a.name })] }, a.id)) }) }) })] }));
}
export function ForumView({ channel }) {
    const query = useThreads(channel.id);
    const [tag, setTag] = useState(null);
    return (_jsx("div", { className: "mu-panel", children: _jsx(QueryState, { query: query, isEmpty: (t) => !t.length, empty: { title: 'No threads yet', body: 'Start a thread for long-form questions, guides and bug reports.' }, children: (threads) => _jsxs(_Fragment, { children: [_jsxs("div", { style: { display: 'flex', gap: 4, padding: 8 }, children: [_jsx(Chip, { pressed: !tag, onClick: () => setTag(null), children: "All" }), [...new Set(threads.flatMap((t) => t.tags))].map((t) => _jsx(Chip, { pressed: tag === t, onClick: () => setTag(t), children: t }, t))] }), _jsx("div", { className: "mu-panel-scroll", children: threads.filter((t) => !tag || t.tags.includes(tag)).sort((a, b) => Number(b.pinned) - Number(a.pinned)).map((t) => _jsx(Row, { leading: t.pinned ? _jsx(Pin, { size: 16, color: "var(--mu-accent)", "aria-label": "Pinned" }) : null, title: t.title, sub: `${t.tags.join(', ')} · by ${t.authorId}`, meta: `${t.replyCount} replies`, onClick: () => undefined }, t.id)) })] }) }) }));
}
export function TaskListView({ channelId }) {
    const query = useTasks(channelId);
    const qc = useQueryClient();
    const users = useUsers(query.data?.flatMap((t) => (t.assigneeId ? [t.assigneeId] : [])) ?? []).data ?? [];
    const update = async (t, patch) => { await services().collaboration.updateTask(t.id, patch); await qc.invalidateQueries({ queryKey: qk.tasks(channelId) }); };
    const PRI = { high: 'var(--mu-err)', medium: 'var(--mu-warn)', low: 'var(--mu-text-3)' };
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: query, isEmpty: (t) => !t.length, empty: { title: 'No tasks', body: 'Tasks assigned to you appear here.' }, children: (tasks) => _jsx(_Fragment, { children: ['Open', 'Done'].map((label) => _jsx(Section, { label: label, children: tasks.filter((t) => t.done === (label === 'Done')).map((t) => (_jsx(Row, { leading: _jsx("button", { type: "button", className: "mu-icon-btn", "aria-label": t.done ? `Reopen ${t.title}` : `Complete ${t.title}`, onClick: () => void update(t, { done: !t.done }), children: t.done ? _jsx(CheckSquare, { size: 18, color: "var(--mu-accent)" }) : _jsx(Square, { size: 18 }) }), title: _jsx("span", { style: { textDecoration: t.done ? 'line-through' : undefined }, children: t.title }), sub: t.assigneeId ? `Assigned to ${users.find((u) => u.id === t.assigneeId)?.displayName ?? t.assigneeId}` : 'Unassigned', meta: t.due ?? '', trailing: _jsx("span", { className: "mu-tag", style: { color: PRI[t.priority] }, children: t.priority }) }, t.id))) }, label)) }) }) }));
}
export function PollView({ channel }) {
    const query = usePolls(channel.id);
    const qc = useQueryClient();
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", style: { padding: 12, gap: 10 }, children: _jsx(QueryState, { query: query, children: (polls) => _jsx(_Fragment, { children: polls.map((p) => {
                    const total = p.options.reduce((a, o, i) => a + o.votes + (p.myVote === i ? 1 : 0), 0) || 1;
                    return (_jsxs("fieldset", { style: { border: '1px solid var(--mu-line)', borderRadius: 5, padding: '10px 12px', maxWidth: 520 }, children: [_jsx("legend", { style: { fontWeight: 600, padding: '0 4px' }, children: p.question }), p.options.map((o, i) => {
                                const n = o.votes + (p.myVote === i ? 1 : 0);
                                const pct = Math.round((n * 100) / total);
                                return (_jsxs("button", { type: "button", "aria-pressed": p.myVote === i, disabled: p.closed, onClick: () => services().collaboration.vote(p.id, p.myVote === i ? null : i).then(() => qc.invalidateQueries({ queryKey: qk.polls(channel.id) })), style: { position: 'relative', display: 'flex', width: '100%', height: 30, marginTop: 5, alignItems: 'center', padding: '0 10px', border: `1px solid ${p.myVote === i ? 'var(--mu-accent)' : 'var(--mu-line-2)'}`, borderRadius: 4, background: 'var(--mu-bg-0)', overflow: 'hidden' }, children: [_jsx("span", { "aria-hidden": true, style: { position: 'absolute', inset: 0, width: `${pct}%`, background: p.myVote === i ? 'var(--mu-accent-soft)' : 'var(--mu-bg-3)' } }), _jsx("span", { style: { position: 'relative', flex: 1, textAlign: 'left' }, children: o.label }), _jsxs("span", { className: "mu-mono", style: { position: 'relative', fontSize: 11.5 }, children: [pct, "%"] })] }, o.label));
                            })] }, p.id));
                }) }) }) }));
}
/** Application questionnaires and forms: one schema-driven renderer with validation from the service. */
export function FormView({ channel }) {
    const query = useForm(channel.id);
    const qc = useQueryClient();
    const [answers, setAnswers] = useState({});
    const [error, setError] = useState(null);
    const submit = async (f) => {
        try {
            await services().collaboration.submitForm(f.id, answers);
            setError(null);
            await qc.invalidateQueries({ queryKey: qk.form(channel.id) });
        }
        catch (e) {
            setError(e.message);
        }
    };
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", style: { padding: '18px 22px' }, children: _jsx(QueryState, { query: query, children: (f) => (_jsxs("form", { style: { maxWidth: 620, display: 'grid', gap: 14 }, onSubmit: (e) => { e.preventDefault(); void submit(f); }, children: [_jsxs("div", { children: [_jsx("h2", { style: { margin: 0, fontSize: 19 }, children: f.title }), _jsx("p", { style: { margin: '4px 0 0', color: 'var(--mu-text-2)' }, children: f.description })] }), f.myResponse && _jsx("p", { role: "status", style: { margin: 0, color: 'var(--mu-ok)' }, children: f.kind === 'application' ? 'Application submitted, pending review.' : 'Response recorded. You can update it until the form closes.' }), f.fields.map((field) => (_jsxs("label", { style: { display: 'grid', gap: 5, fontWeight: 600, fontSize: 12.5 }, children: [_jsxs("span", { children: [field.label, field.required && _jsx("span", { "aria-hidden": true, style: { color: 'var(--mu-err)' }, children: " *" })] }), field.help && _jsx("span", { style: { fontWeight: 400, color: 'var(--mu-text-3)' }, children: field.help }), field.kind === 'choice'
                                ? _jsx(Segmented, { label: field.label, value: answers[field.id] ?? '', onChange: (v) => setAnswers({ ...answers, [field.id]: v }), options: (field.options ?? []).map((o) => ({ value: o, label: o })) })
                                : field.kind === 'textarea'
                                    ? _jsx("textarea", { className: "mu-input", style: { height: 'auto', padding: 8 }, rows: 3, required: field.required, value: answers[field.id] ?? '', onChange: (e) => setAnswers({ ...answers, [field.id]: e.target.value }) })
                                    : _jsx("input", { className: "mu-input", required: field.required, value: answers[field.id] ?? '', onChange: (e) => setAnswers({ ...answers, [field.id]: e.target.value }) })] }, field.id))), error && _jsx("p", { role: "alert", style: { margin: 0, color: 'var(--mu-err)' }, children: error }), _jsx("div", { children: _jsx(Button, { variant: "primary", type: "submit", children: f.kind === 'application' ? 'Submit application' : 'Submit response' }) })] })) }) }));
}
export function MemberAvatarList({ ids }) {
    const users = useUsers(ids).data ?? [];
    return _jsx(_Fragment, { children: users.map((u) => _jsx(Avatar, { name: u.displayName, presence: u.presence }, u.id)) });
}
