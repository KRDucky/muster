import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Check, CheckSquare, Pin, Square, Upload } from 'lucide-react';
import MarkdownIt from 'markdown-it';
import DOMPurify from 'dompurify';
import type { Channel, FormDefinition, TaskItem } from '@/types/models';
import { services } from '@/services/container';
import { qk, useDocContent, useForm, useMessages, usePolls, useTasks, useThreads, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, Chip, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';

/** Purpose-built, non-chat channel views. Each takes the channel and reads via query hooks. */

const md = new MarkdownIt({ html: false, linkify: true });
const Prose = ({ markdown }: { markdown: string }) => <article className="mu-prose" dangerouslySetInnerHTML={{ __html: DOMPurify.sanitize(md.render(markdown)) }} />;

export function AnnouncementView({ channel }: { channel: Channel }) {
  const query = useMessages(channel.id);
  const qc = useQueryClient();
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: 12, gap: 10 }}>
      <QueryState query={query} isEmpty={(d) => !d.items.length} empty={{ title: 'No announcements', body: 'Officers post here; everyone acknowledges.' }}>
        {(d) => <>{d.items.map((m) => { const ack = m.reactions.find((r) => r.emoji === '✓'); return (
          <article key={m.id} style={{ border: '1px solid var(--mu-line)', borderRadius: 5, padding: '12px 14px', maxWidth: 760 }}>
            <div style={{ fontSize: 11, color: 'var(--mu-text-3)' }}>{new Date(m.createdAt).toLocaleString()}</div>
            <Prose markdown={m.body} />
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--mu-text-3)' }}>
              <span style={{ flex: 1 }}>{ack?.count ?? 0} members acknowledged</span>
              <Button icon={Check} variant={ack?.byMe ? undefined : 'primary'} onClick={() => services().messaging.toggleReaction(m.id, '✓').then(() => qc.invalidateQueries({ queryKey: qk.messages(channel.id) }))}>{ack?.byMe ? 'Acknowledged' : 'Acknowledge'}</Button>
            </div>
          </article>); })}</>}
      </QueryState>
    </div>
  );
}

/** Welcome, rules and blog channels render a document owned by the channel. */
export function PageView({ channel }: { channel: Channel }) {
  const query = useDocContent(channel.id);
  const [accepted, setAccepted] = useState(false);
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: '18px 22px' }}>
      <QueryState query={query} isEmpty={(c) => !c.markdown} empty={{ title: 'Nothing here yet', body: 'Moderators can write this page in the document editor.' }}>
        {(c) => <div style={{ maxWidth: 760 }}>
          {channel.type === 'welcome' && <div className="mu-placeholder" style={{ height: 110, marginBottom: 14 }}>community banner</div>}
          <Prose markdown={c.markdown} />
          {channel.type === 'rules' && <Button variant={accepted ? undefined : 'primary'} icon={accepted ? Check : undefined} onClick={() => setAccepted(true)}>{accepted ? 'Rules accepted' : 'I have read and accept the rules'}</Button>}
        </div>}
      </QueryState>
    </div>
  );
}

export function MediaView({ channel }: { channel: Channel }) {
  const query = useMessages(channel.id);
  const [kind, setKind] = useState<'all' | 'image' | 'video'>('all');
  const toast = useUi((s) => s.toast);
  return (
    <div className="mu-panel">
      <div style={{ display: 'flex', gap: 6, padding: 8, borderBottom: '1px solid var(--mu-line)' }}>
        <Segmented label="Media type" value={kind} onChange={setKind} options={[{ value: 'all', label: 'All' }, { value: 'image', label: 'Images' }, { value: 'video', label: 'Videos' }]} />
        <span style={{ flex: 1 }} /><Button icon={Upload} onClick={() => toast('Uploads go through the attachment service (not mocked yet).')}>Upload</Button>
      </div>
      <div className="mu-panel-scroll" style={{ padding: 12 }}>
        <QueryState query={query}>{(d) => <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(170px, 1fr))', gap: 10 }}>{d.items.flatMap((m) => m.attachments).filter((a) => kind === 'all' || a.kind === kind).map((a) => <figure key={a.id} style={{ margin: 0 }}><div className="mu-placeholder" style={{ aspectRatio: '4/3' }}>{a.kind}</div><figcaption style={{ fontSize: 12, marginTop: 4 }}>{a.name}</figcaption></figure>)}</div>}</QueryState>
      </div>
    </div>
  );
}

export function ForumView({ channel }: { channel: Channel }) {
  const query = useThreads(channel.id);
  const [tag, setTag] = useState<string | null>(null);
  return (
    <div className="mu-panel">
      <QueryState query={query} isEmpty={(t) => !t.length} empty={{ title: 'No threads yet', body: 'Start a thread for long-form questions, guides and bug reports.' }}>
        {(threads) => <>
          <div style={{ display: 'flex', gap: 4, padding: 8 }}><Chip pressed={!tag} onClick={() => setTag(null)}>All</Chip>{[...new Set(threads.flatMap((t) => t.tags))].map((t) => <Chip key={t} pressed={tag === t} onClick={() => setTag(t)}>{t}</Chip>)}</div>
          <div className="mu-panel-scroll">{threads.filter((t) => !tag || t.tags.includes(tag)).sort((a, b) => Number(b.pinned) - Number(a.pinned)).map((t) => <Row key={t.id} leading={t.pinned ? <Pin size={16} color="var(--mu-accent)" aria-label="Pinned" /> : null} title={t.title} sub={`${t.tags.join(', ')} · by ${t.authorId}`} meta={`${t.replyCount} replies`} onClick={() => undefined} />)}</div>
        </>}
      </QueryState>
    </div>
  );
}

export function TaskListView({ channelId }: { channelId: string | null }) {
  const query = useTasks(channelId);
  const qc = useQueryClient();
  const users = useUsers(query.data?.flatMap((t) => (t.assigneeId ? [t.assigneeId] : [])) ?? []).data ?? [];
  const update = async (t: TaskItem, patch: Partial<TaskItem>) => { await services().collaboration.updateTask(t.id, patch); await qc.invalidateQueries({ queryKey: qk.tasks(channelId) }); };
  const PRI = { high: 'var(--mu-err)', medium: 'var(--mu-warn)', low: 'var(--mu-text-3)' } as const;
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={query} isEmpty={(t) => !t.length} empty={{ title: 'No tasks', body: 'Tasks assigned to you appear here.' }}>
        {(tasks) => <>{(['Open', 'Done'] as const).map((label) => <Section key={label} label={label}>{tasks.filter((t) => t.done === (label === 'Done')).map((t) => (
          <Row key={t.id} leading={<button type="button" className="mu-icon-btn" aria-label={t.done ? `Reopen ${t.title}` : `Complete ${t.title}`} onClick={() => void update(t, { done: !t.done })}>{t.done ? <CheckSquare size={18} color="var(--mu-accent)" /> : <Square size={18} />}</button>}
            title={<span style={{ textDecoration: t.done ? 'line-through' : undefined }}>{t.title}</span>} sub={t.assigneeId ? `Assigned to ${users.find((u) => u.id === t.assigneeId)?.displayName ?? t.assigneeId}` : 'Unassigned'}
            meta={t.due ?? ''} trailing={<span className="mu-tag" style={{ color: PRI[t.priority] }}>{t.priority}</span>} />))}</Section>)}</>}
      </QueryState>
    </div>
  );
}

export function PollView({ channel }: { channel: Channel }) {
  const query = usePolls(channel.id);
  const qc = useQueryClient();
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: 12, gap: 10 }}>
      <QueryState query={query}>{(polls) => <>{polls.map((p) => { const total = p.options.reduce((a, o, i) => a + o.votes + (p.myVote === i ? 1 : 0), 0) || 1; return (
        <fieldset key={p.id} style={{ border: '1px solid var(--mu-line)', borderRadius: 5, padding: '10px 12px', maxWidth: 520 }}>
          <legend style={{ fontWeight: 600, padding: '0 4px' }}>{p.question}</legend>
          {p.options.map((o, i) => { const n = o.votes + (p.myVote === i ? 1 : 0); const pct = Math.round((n * 100) / total); return (
            <button key={o.label} type="button" aria-pressed={p.myVote === i} disabled={p.closed} onClick={() => services().collaboration.vote(p.id, p.myVote === i ? null : i).then(() => qc.invalidateQueries({ queryKey: qk.polls(channel.id) }))} style={{ position: 'relative', display: 'flex', width: '100%', height: 30, marginTop: 5, alignItems: 'center', padding: '0 10px', border: `1px solid ${p.myVote === i ? 'var(--mu-accent)' : 'var(--mu-line-2)'}`, borderRadius: 4, background: 'var(--mu-bg-0)', overflow: 'hidden' }}>
              <span aria-hidden style={{ position: 'absolute', inset: 0, width: `${pct}%`, background: p.myVote === i ? 'var(--mu-accent-soft)' : 'var(--mu-bg-3)' }} />
              <span style={{ position: 'relative', flex: 1, textAlign: 'left' }}>{o.label}</span><span className="mu-mono" style={{ position: 'relative', fontSize: 11.5 }}>{pct}%</span>
            </button>); })}
        </fieldset>); })}</>}</QueryState>
    </div>
  );
}

/** Application questionnaires and forms: one schema-driven renderer with validation from the service. */
export function FormView({ channel }: { channel: Channel }) {
  const query = useForm(channel.id);
  const qc = useQueryClient();
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const submit = async (f: FormDefinition) => {
    try { await services().collaboration.submitForm(f.id, answers); setError(null); await qc.invalidateQueries({ queryKey: qk.form(channel.id) }); }
    catch (e) { setError((e as Error).message); }
  };
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: '18px 22px' }}>
      <QueryState query={query}>{(f) => (
        <form style={{ maxWidth: 620, display: 'grid', gap: 14 }} onSubmit={(e) => { e.preventDefault(); void submit(f); }}>
          <div><h2 style={{ margin: 0, fontSize: 19 }}>{f.title}</h2><p style={{ margin: '4px 0 0', color: 'var(--mu-text-2)' }}>{f.description}</p></div>
          {f.myResponse && <p role="status" style={{ margin: 0, color: 'var(--mu-ok)' }}>{f.kind === 'application' ? 'Application submitted, pending review.' : 'Response recorded. You can update it until the form closes.'}</p>}
          {f.fields.map((field) => (
            <label key={field.id} style={{ display: 'grid', gap: 5, fontWeight: 600, fontSize: 12.5 }}>
              <span>{field.label}{field.required && <span aria-hidden style={{ color: 'var(--mu-err)' }}> *</span>}</span>
              {field.help && <span style={{ fontWeight: 400, color: 'var(--mu-text-3)' }}>{field.help}</span>}
              {field.kind === 'choice'
                ? <Segmented label={field.label} value={answers[field.id] ?? ''} onChange={(v) => setAnswers({ ...answers, [field.id]: v })} options={(field.options ?? []).map((o) => ({ value: o, label: o }))} />
                : field.kind === 'textarea'
                  ? <textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={3} required={field.required} value={answers[field.id] ?? ''} onChange={(e) => setAnswers({ ...answers, [field.id]: e.target.value })} />
                  : <input className="mu-input" required={field.required} value={answers[field.id] ?? ''} onChange={(e) => setAnswers({ ...answers, [field.id]: e.target.value })} />}
            </label>
          ))}
          {error && <p role="alert" style={{ margin: 0, color: 'var(--mu-err)' }}>{error}</p>}
          <div><Button variant="primary" type="submit">{f.kind === 'application' ? 'Submit application' : 'Submit response'}</Button></div>
        </form>
      )}</QueryState>
    </div>
  );
}

export function MemberAvatarList({ ids }: { ids: string[] }) {
  const users = useUsers(ids).data ?? [];
  return <>{users.map((u) => <Avatar key={u.id} name={u.displayName} presence={u.presence} />)}</>;
}
