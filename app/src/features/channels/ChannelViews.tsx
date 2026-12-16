import { useEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ArrowLeft, Check, CheckSquare, LayoutList, Lock, LockOpen, Pencil, Pin, Plus, Reply, Square, Trash2, Upload } from 'lucide-react';
import { openForumBoard } from '@/features/workspaces/actions';
import { groupOfChannel } from '@/features/communities/groups';
import MarkdownIt from 'markdown-it';
import { sanitize } from '@/lib/sanitize';
import type { Channel, TaskItem } from '@/types/models';
import { services } from '@/services/container';
import { qk, useCommunities, useMedia, useMeFor, useMembers, useMessages, usePolls, useTasks, useThread, useThreads, useUsers } from '@/hooks/queries';
import { renderMessage } from '@/features/messaging/markup';
import { AttachmentList, MediaPreview, MediaViewer } from '@/features/messaging/Attachments';
import { useEmoteImages } from '@/features/messaging/emotes';
import { canManageStructure } from '@/features/communities/StructureDialogs';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, Chip, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { LeftOutNotice } from '@/components/ui/LeftOutNotice';
import { useSignedInServers } from '@/components/ui/ServerPicker';
import { problemOf } from '@/lib/problem';
import { formatDateTime } from '@/lib/dates';

/** Purpose-built, non-chat channel views. Each takes the channel and reads via query hooks. */

const md = new MarkdownIt({ html: false, linkify: true });
const Prose = ({ markdown }: { markdown: string }) => <article className="mu-prose" dangerouslySetInnerHTML={{ __html: sanitize(md.render(markdown)) }} />;

export function AnnouncementView({ channel }: { channel: Channel }) {
  const query = useMessages(channel.id);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: 12, gap: 10 }}>
      <QueryState query={query} isEmpty={(d) => !d.items.length} empty={{ title: 'No announcements', body: 'Officers post here; everyone acknowledges.' }}>
        {(d) => <>{d.items.map((m) => { const ack = m.reactions.find((r) => r.emoji === '✅'); return (
          <article key={m.id} style={{ border: '1px solid var(--mu-line)', borderRadius: 5, padding: '12px 14px', maxWidth: 760 }}>
            <div style={{ fontSize: 11, color: 'var(--mu-text-3)' }}>{new Date(m.createdAt).toLocaleString()}</div>
            <Prose markdown={m.body} />
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--mu-text-3)' }}>
              <span style={{ flex: 1 }}>{ack?.count ?? 0} members acknowledged</span>
              <Button icon={Check} variant={ack?.byMe ? undefined : 'primary'} onClick={() => services().messaging.setReaction(m.id, '✅', !ack?.byMe).then(() => qc.invalidateQueries({ queryKey: qk.messages(channel.id) }), (e: unknown) => toast(problemOf(e)))}>{ack?.byMe ? 'Acknowledged' : 'Acknowledge'}</Button>
            </div>
          </article>); })}</>}
      </QueryState>
    </div>
  );
}

const MAX_POST_FILES = 10;

/** Welcome, rules and blog channels render a document owned by the channel. */
export function MediaView({ channel }: { channel: Channel }) {
  const [kind, setKind] = useState<'all' | 'image' | 'video'>('all');
  const query = useMedia(channel.id, kind === 'all' ? undefined : kind);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const picker = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [viewing, setViewing] = useState<number | null>(null);
  /**
   * A gallery post is a message whose files are images or videos (API.md "Media channels"), at most 10 of them.
   * Files that upload are posted even when others fail; the failed and left-out ones are named.
   */
  const upload = async (picked: File[]) => {
    if (!picked.length) return;
    const chosen = picked.slice(0, MAX_POST_FILES);
    const leftOut = picked.length - chosen.length;
    setBusy(true);
    try {
      const results = await Promise.allSettled(chosen.map((f) => services().files.upload(channel.id, f)));
      const sent = results.flatMap((r) => (r.status === 'fulfilled' ? [r.value] : []));
      const failed = results.flatMap((r, i) => (r.status === 'rejected' ? [`${chosen[i]!.name} (${problemOf(r.reason)})`] : []));
      const notes = [
        ...(failed.length ? [`Couldn't upload ${failed.join(', ')}.`] : []),
        ...(leftOut ? [`${leftOut} ${leftOut === 1 ? 'file was' : 'files were'} left out: a post holds at most ${MAX_POST_FILES}.`] : []),
      ];
      if (notes.length) toast(notes.join(' '));
      if (!sent.length) return;
      await services().messaging.send(channel.id, '', { attachmentIds: sent.map((a) => a.id) });
      await qc.invalidateQueries({ queryKey: ['media', channel.id] });
    } catch (e) { toast(problemOf(e)); } finally { setBusy(false); }
  };
  return (
    <div className="mu-panel">
      <div style={{ display: 'flex', gap: 6, padding: 8, borderBottom: '1px solid var(--mu-line)' }}>
        <Segmented label="Media type" value={kind} onChange={setKind} options={[{ value: 'all', label: 'All' }, { value: 'image', label: 'Images' }, { value: 'video', label: 'Videos' }]} />
        <span style={{ flex: 1 }} /><Button icon={Upload} disabled={busy} onClick={() => picker.current?.click()}>{busy ? 'Uploading…' : 'Upload'}</Button>
        <input ref={picker} type="file" multiple hidden accept="image/png,image/jpeg,image/gif,image/webp,video/mp4,video/webm" aria-label="Choose images or videos to upload" onChange={(e) => { const chosen = [...(e.target.files ?? [])]; e.target.value = ''; void upload(chosen); }} />
      </div>
      <div className="mu-panel-scroll" style={{ padding: 12 }}>
        <QueryState query={query} isEmpty={(items) => !items.length} empty={{ title: 'Nothing here yet', body: 'Upload screenshots and clips for everyone to see.' }}>
          {(items) => <><div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(170px, 1fr))', gap: 10 }}>{items.map((a, i) => (
            <figure key={a.id} style={{ margin: 0 }}><MediaPreview attachment={a} height={160} onOpen={() => setViewing(i)} /><figcaption style={{ fontSize: 12, marginTop: 4, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{a.name}</figcaption></figure>
          ))}</div>
          {viewing !== null && <MediaViewer items={items} index={Math.min(viewing, items.length - 1)} onIndex={setViewing} onClose={() => setViewing(null)} />}</>}
        </QueryState>
      </div>
    </div>
  );
}

export function ForumView({ channel }: { channel: Channel }) {
  const query = useThreads(channel.id);
  const [tag, setTag] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [composing, setComposing] = useState(false);
  const authors = useUsers([...new Set((query.data ?? []).flatMap((t) => (t.authorId ? [t.authorId] : [])))]).data ?? [];
  const nameOf = (id: string | null) => (id ? authors.find((u) => u.id === id)?.displayName ?? 'Someone' : 'Deleted account');
  // As in Guilded, a forum channel is one sub-forum of the community's board.
  // Opening the forum reads it, as opening a text channel does; new posts while it is open are read too.
  const latest = (query.data ?? []).reduce((max, t) => (t.lastActivityAt > max ? t.lastActivityAt : max), '');
  useEffect(() => {
    if (!latest || document.visibilityState === 'hidden') return;
    void services().communities.markRead(channel.id).catch(() => undefined);
  }, [latest, channel.id]);
  const allForums = channel.communityId ? <Button icon={LayoutList} variant="ghost" onClick={() => openForumBoard(channel.communityId!, groupOfChannel({ groupId: channel.groupId, communityId: channel.communityId! }))}>All forums</Button> : null;
  if (open) return <ThreadView threadId={open} channel={channel} onBack={() => setOpen(null)} />;
  if (composing) return <NewThread channelId={channel.id} onDone={(id) => { setComposing(false); if (id) setOpen(id); }} />;
  return (
    <div className="mu-panel">
      <QueryState query={query} isEmpty={(t) => !t.length} empty={{ title: 'No threads yet', body: 'Start a thread for long-form questions, guides and bug reports.', action: <div style={{ display: 'flex', gap: 6 }}><Button icon={Plus} variant="primary" onClick={() => setComposing(true)}>New thread</Button>{allForums}</div> }}>
        {(threads) => <>
          <div style={{ display: 'flex', gap: 4, padding: 8, alignItems: 'center', flexWrap: 'wrap' }}>
            <Chip pressed={!tag} onClick={() => setTag(null)}>All</Chip>{[...new Set(threads.flatMap((t) => t.tags))].map((t) => <Chip key={t} pressed={tag === t} onClick={() => setTag(t)}>{t}</Chip>)}
            <span style={{ flex: 1 }} />{allForums}<Button icon={Plus} onClick={() => setComposing(true)}>New thread</Button>
          </div>
          <div className="mu-panel-scroll">{threads.filter((t) => !tag || t.tags.includes(tag)).sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.lastActivityAt.localeCompare(a.lastActivityAt)).map((t) => <Row key={t.id} leading={t.pinned ? <Pin size={16} color="var(--mu-accent)" aria-label="Pinned" /> : t.locked ? <Lock size={16} aria-label="Locked" /> : null} title={t.title} sub={`${t.tags.length ? `${t.tags.join(', ')} · ` : ''}by ${nameOf(t.authorId)}`} meta={`${t.replyCount} replies`} onClick={() => setOpen(t.id)} />)}</div>
        </>}
      </QueryState>
    </div>
  );
}

/** Thread detail: opening post, replies (Markdown or BBCode, sanitised) and a reply composer. */
function ThreadView({ threadId, channel, onBack }: { threadId: string; channel: Channel; onBack: () => void }) {
  const channelId = channel.id;
  const query = useThread(threadId);
  const qc = useQueryClient();
  const me = useMeFor(channelId).data;
  const moderator = canManageStructure(useCommunities().data?.find((c) => c.id === channel.communityId));
  const authors = useUsers([...new Set(query.data?.posts.flatMap((p) => (p.authorId ? [p.authorId] : [])) ?? [])]).data ?? [];
  const [editing, setEditing] = useState<{ title: string; tags: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const refreshThread = () => Promise.all([qc.invalidateQueries({ queryKey: qk.thread(threadId) }), qc.invalidateQueries({ queryKey: qk.threads(channelId) })]);
  /** A thread change in the server's words when refused (locked, archived, not allowed). */
  const change = async (patch: Parameters<ReturnType<typeof services>['collaboration']['updateThread']>[1]) => {
    try {
      await services().collaboration.updateThread(threadId, patch);
      setError(null);
      // Pinning or locking leaves a title edit in progress open.
      if (patch.title !== undefined || patch.tags !== undefined) setEditing(null);
      await refreshThread();
    }
    catch (e) { setError((e as Error).message); }
  };
  const remove = async () => {
    if (!window.confirm('Delete this thread and every post in it?')) return;
    try { await services().collaboration.deleteThread(threadId); await qc.invalidateQueries({ queryKey: qk.threads(channelId) }); onBack(); }
    catch (e) { setError((e as Error).message); }
  };
  const [text, setText] = useState('');
  const [replyTo, setReplyTo] = useState<string | null>(null);
  const emotes = useEmoteImages(channel.communityId);
  const opts = { meHandle: me?.handle ?? '', emotes };
  const send = async () => {
    try {
      await services().collaboration.reply(threadId, text, replyTo ? { replyToId: replyTo } : undefined);
      setText(''); setReplyTo(null); setError(null);
      await Promise.all([qc.invalidateQueries({ queryKey: qk.thread(threadId) }), qc.invalidateQueries({ queryKey: qk.threads(channelId) })]);
    } catch (e) { setError((e as Error).message); }
  };
  const mayReply = (locked: boolean) => !locked || moderator;
  return (
    <div className="mu-panel">
      {query.isError && <div style={{ padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }}><Button icon={ArrowLeft} variant="ghost" onClick={onBack}>Threads</Button></div>}
      <QueryState query={query}>
        {({ thread, posts }) => <>
          <div style={{ display: 'flex', gap: 8, alignItems: 'center', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }}>
            <Button icon={ArrowLeft} variant="ghost" onClick={onBack}>Threads</Button>
            <strong style={{ flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{thread.title}</strong>
            {thread.tags.map((t) => <span key={t} className="mu-tag">{t}</span>)}
            {thread.locked && <span className="mu-tag" style={{ color: 'var(--mu-text-3)', display: 'inline-flex', gap: 3, alignItems: 'center' }}><Lock size={11} aria-hidden />Locked</span>}
            {(moderator || (!!me && thread.authorId === me.id)) && <IconButton icon={Pencil} label="Edit thread" onClick={() => setEditing({ title: thread.title, tags: thread.tags.join(', ') })} />}
            {moderator && <IconButton icon={Pin} label={thread.pinned ? 'Unpin thread' : 'Pin thread'} onClick={() => void change({ pinned: !thread.pinned })} />}
            {moderator && <IconButton icon={thread.locked ? LockOpen : Lock} label={thread.locked ? 'Unlock thread' : 'Lock thread'} onClick={() => void change({ locked: !thread.locked })} />}
            {(moderator || (!!me && thread.authorId === me.id)) && <IconButton icon={Trash2} label="Delete thread" onClick={() => void remove()} />}
          </div>
          {editing && (
            <form style={{ display: 'flex', gap: 6, padding: 8, borderBottom: '1px solid var(--mu-line)', flexWrap: 'wrap' }} onSubmit={(e) => { e.preventDefault(); void change({ title: editing.title, tags: editing.tags.split(',').map((t) => t.trim()).filter(Boolean) }); }}>
              <input className="mu-input" style={{ flex: 2, minWidth: 160 }} aria-label="Thread title" required maxLength={120} value={editing.title} onChange={(e) => setEditing({ ...editing, title: e.target.value })} />
              <input className="mu-input" style={{ flex: 1, minWidth: 120 }} aria-label="Thread tags, comma separated" value={editing.tags} onChange={(e) => setEditing({ ...editing, tags: e.target.value })} />
              <Button variant="primary" type="submit">Save</Button><Button variant="ghost" onClick={() => setEditing(null)}>Cancel</Button>
            </form>
          )}
          <div className="mu-panel-scroll" style={{ padding: 12, gap: 10 }}>
            {posts.map((p, i) => {
              const author = p.authorId ? authors.find((u) => u.id === p.authorId)?.displayName ?? 'Someone' : 'Deleted account';
              const parent = p.replyToId ? posts.find((x) => x.id === p.replyToId) : undefined;
              return (
                <article key={p.id} aria-label={`${i === 0 ? 'Opening post' : 'Reply'} by ${author}`} style={{ display: 'flex', gap: 10, maxWidth: 760, padding: '8px 0', borderBottom: '1px solid var(--mu-line)' }}>
                  <Avatar name={author} size={30} />
                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div style={{ display: 'flex', gap: 8, alignItems: 'baseline', fontSize: 12 }}><strong>{author}</strong><span style={{ color: 'var(--mu-text-3)' }}>{new Date(p.createdAt).toLocaleString()}</span>{i === 0 && <span className="mu-tag">Original post</span>}</div>
                    {parent && <div style={{ fontSize: 11.5, color: 'var(--mu-text-3)', margin: '2px 0' }}>Replying to {authors.find((u) => u.id === parent.authorId)?.displayName ?? 'a post'}</div>}
                    <div className="mu-prose" dangerouslySetInnerHTML={{ __html: renderMessage(p.body, p.markup, opts) }} />
                    <AttachmentList attachments={p.attachments ?? []} from={p} />
                    {mayReply(thread.locked) && <Button icon={Reply} variant="ghost" onClick={() => setReplyTo(p.id)}>Reply</Button>}
                  </div>
                </article>
              );
            })}
          </div>
          {error && !mayReply(thread.locked) && <p role="alert" className="mu-error-text" style={{ padding: '6px 10px', fontSize: 12 }}>{error}</p>}
          {!mayReply(thread.locked) ? <p role="note" style={{ margin: 0, padding: 10, borderTop: '1px solid var(--mu-line)', fontSize: 12, color: 'var(--mu-text-3)' }}>Moderators locked this thread. Replies are closed.</p> : (
            <form style={{ display: 'grid', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)' }} onSubmit={(e) => { e.preventDefault(); void send(); }}>
              {thread.locked && <span role="note" style={{ fontSize: 12, color: 'var(--mu-text-3)', display: 'inline-flex', gap: 4, alignItems: 'center' }}><Lock size={12} aria-hidden />Locked: only moderators can reply.</span>}
              {replyTo && <span style={{ fontSize: 12, color: 'var(--mu-text-2)' }}>Replying to a post · <button type="button" className="mu-chip" onClick={() => setReplyTo(null)}>cancel</button></span>}
              <textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={3} aria-label="Write a reply" placeholder="Write a reply. Markdown supported." value={text} onChange={(e) => setText(e.target.value)} />
              {error && <p role="alert" className="mu-error-text" style={{ fontSize: 12 }}>{error}</p>}
              <div><Button variant="primary" type="submit" disabled={!text.trim()}>Post reply</Button></div>
            </form>
          )}
        </>}
      </QueryState>
    </div>
  );
}

function NewThread({ channelId, onDone }: { channelId: string; onDone: (threadId: string | null) => void }) {
  const qc = useQueryClient();
  const [form, setForm] = useState({ title: '', tags: '', body: '' });
  const [error, setError] = useState<string | null>(null);
  const submit = async () => {
    try {
      const t = await services().collaboration.createThread(channelId, { title: form.title, tags: form.tags.split(',').map((s) => s.trim()).filter(Boolean), body: form.body });
      await qc.invalidateQueries({ queryKey: qk.threads(channelId) });
      onDone(t.id);
    } catch (e) { setError((e as Error).message); }
  };
  return (
    <form className="mu-panel mu-panel-scroll" style={{ padding: 16, gap: 10, maxWidth: 680 }} onSubmit={(e) => { e.preventDefault(); void submit(); }}>
      <h2 style={{ margin: 0, fontSize: 16 }}>New thread</h2>
      <input className="mu-input" aria-label="Title" placeholder="Title" required value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} />
      <input className="mu-input" aria-label="Tags, comma separated" placeholder="Tags, comma separated" value={form.tags} onChange={(e) => setForm({ ...form, tags: e.target.value })} />
      <textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={8} aria-label="Opening post" placeholder="Opening post. Markdown supported." value={form.body} onChange={(e) => setForm({ ...form, body: e.target.value })} />
      {error && <p role="alert" className="mu-error-text">{error}</p>}
      <div style={{ display: 'flex', gap: 8 }}><Button variant="primary" type="submit">Post thread</Button><Button variant="ghost" onClick={() => onDone(null)}>Cancel</Button></div>
    </form>
  );
}

const PRIORITY_COLOR = { high: 'var(--mu-err)', medium: 'var(--mu-warn)', low: 'var(--mu-text-3)' } as const;
const PRIORITIES = ['high', 'medium', 'low'] as const;

/**
 * A list channel's tasks (`channelId`), or My tasks (`null`): my personal tasks and those assigned to me on every
 * signed-in server. Anyone who may post adds and changes tasks; the creator or the owner deletes them.
 */
export function TaskListView({ channelId, communityId }: { channelId: string | null; communityId?: string }) {
  const query = useTasks(channelId);
  const qc = useQueryClient();
  const members = useMembers(communityId ?? '').data ?? [];
  const users = useUsers(query.data?.flatMap((t) => (t.assigneeId ? [t.assigneeId] : [])) ?? []).data ?? [];
  const servers = useSignedInServers();
  const moderator = canManageStructure(useCommunities().data?.find((c) => c.id === communityId));
  const [problem, setProblem] = useState<string | null>(null);
  const [draft, setDraft] = useState({ title: '', assigneeId: '', due: '', priority: 'medium' as TaskItem['priority'], server: '' });
  // Lists and My tasks share tasks: refresh them all.
  const refresh = () => qc.invalidateQueries({ queryKey: ['tasks'] });
  const run = async (change: () => Promise<unknown>) => {
    try { await change(); setProblem(null); } catch (e) { setProblem(problemOf(e)); }
    await refresh();
  };
  const update = (t: TaskItem, patch: TaskPatch) => run(() => services().collaboration.updateTask(t.id, patch));
  const add = () => {
    const title = draft.title.trim();
    if (!title) return;
    const input = { title, ...(channelId ? { assigneeId: draft.assigneeId || null } : {}), due: draft.due || null, priority: draft.priority };
    void run(async () => {
      await services().collaboration.createTask(channelId, input, channelId ? undefined : (draft.server || servers[0]?.id));
      setDraft((d) => ({ ...d, title: '', assigneeId: '', due: '' }));
    });
  };
  const nameOf = (id: string) => members.find((u) => u.id === id)?.displayName ?? users.find((u) => u.id === id)?.displayName ?? 'Someone';
  return (
    <div className="mu-panel mu-panel-scroll">
      {channelId === null && <LeftOutNotice list="tasks" queryKey={qk.tasks(null)} />}
      <form style={{ display: 'flex', flexWrap: 'wrap', gap: 6, padding: '8px 12px', borderBottom: '1px solid var(--mu-line)' }} onSubmit={(e) => { e.preventDefault(); add(); }}>
        <input className="mu-input" style={{ flex: '1 1 180px' }} aria-label="New task" placeholder="New task" maxLength={200} value={draft.title} onChange={(e) => setDraft({ ...draft, title: e.target.value })} />
        {channelId
          ? <select className="mu-input" aria-label="Assign new task to" value={draft.assigneeId} onChange={(e) => setDraft({ ...draft, assigneeId: e.target.value })}><option value="">Unassigned</option>{members.map((u) => <option key={u.id} value={u.id}>{u.displayName}</option>)}</select>
          : servers.length > 1 && <select className="mu-input" aria-label="Keep on server" value={draft.server || servers[0]?.id} onChange={(e) => setDraft({ ...draft, server: e.target.value })}>{servers.map((s) => <option key={s.id} value={s.id}>{s.host}</option>)}</select>}
        <input className="mu-input" type="date" aria-label="New task due" value={draft.due} onChange={(e) => setDraft({ ...draft, due: e.target.value })} />
        <select className="mu-input" aria-label="New task priority" value={draft.priority} onChange={(e) => setDraft({ ...draft, priority: e.target.value as TaskItem['priority'] })}>{PRIORITIES.map((p) => <option key={p} value={p}>{p}</option>)}</select>
        <Button variant="primary" type="submit" icon={Plus}>Add task</Button>
      </form>
      {problem && <p role="alert" className="mu-error-text" style={{ margin: '6px 12px' }}>{problem}</p>}
      <QueryState query={query} isEmpty={(t) => !t.length} empty={{ title: 'No tasks', body: channelId ? 'Add the first task above.' : 'Your personal tasks and tasks assigned to you appear here.' }}>
        {(tasks) => <>{(['Open', 'Done'] as const).map((label) => <Section key={label} label={label}>{tasks.filter((t) => t.done === (label === 'Done')).map((t) => (
          <TaskRow key={t.id} task={t} inList={!!channelId && t.channelId !== null} members={members} moderator={moderator} nameOf={nameOf} update={update} remove={() => run(() => services().collaboration.deleteTask(t.id))} />
        ))}</Section>)}</>}
      </QueryState>
    </div>
  );
}

type TaskPatch = Parameters<ReturnType<typeof services>['collaboration']['updateTask']>[1];

/** One task. "Mine" is judged against my account on the task's own server; a personal task is always mine. */
function TaskRow({ task: t, inList, members, moderator, nameOf, update, remove }: {
  task: TaskItem; inList: boolean; members: { id: string; displayName: string }[]; moderator: boolean;
  nameOf: (id: string) => string; update: (t: TaskItem, patch: TaskPatch) => Promise<void>; remove: () => Promise<void>;
}) {
  const me = useMeFor(t.id).data;
  const mayDelete = moderator || t.channelId === null || (!!me && t.creatorId === me.id);
  return (
    <Row leading={<button type="button" className="mu-icon-btn" aria-label={t.done ? `Reopen ${t.title}` : `Complete ${t.title}`} onClick={() => void update(t, { done: !t.done })}>{t.done ? <CheckSquare size={18} color="var(--mu-accent)" /> : <Square size={18} />}</button>}
      title={<span style={{ textDecoration: t.done ? 'line-through' : undefined }}>{t.title}</span>}
      sub={inList ? undefined : t.channelId === null ? 'Personal' : t.assigneeId ? `Assigned to ${nameOf(t.assigneeId)}` : 'Unassigned'}
      trailing={<span style={{ display: 'flex', flexWrap: 'wrap', gap: 4, alignItems: 'center', justifyContent: 'flex-end' }}>
        {inList && <select className="mu-input" aria-label={`Assignee for ${t.title}`} value={t.assigneeId ?? ''} onChange={(e) => void update(t, { assigneeId: e.target.value || null })}><option value="">Unassigned</option>{members.map((u) => <option key={u.id} value={u.id}>{u.displayName}</option>)}{t.assigneeId && !members.some((u) => u.id === t.assigneeId) && <option value={t.assigneeId}>{nameOf(t.assigneeId)}</option>}</select>}
        <DueDay label={`Due day for ${t.title}`} value={t.due} onSave={(due) => void update(t, { due })} />
        <select className="mu-input" aria-label={`Priority for ${t.title}`} style={{ color: PRIORITY_COLOR[t.priority] }} value={t.priority} onChange={(e) => void update(t, { priority: e.target.value as TaskItem['priority'] })}>{PRIORITIES.map((p) => <option key={p} value={p}>{p}</option>)}</select>
        {mayDelete && <IconButton icon={Trash2} label={`Delete ${t.title}`} onClick={() => { if (window.confirm(`Delete the task “${t.title}”?`)) void remove(); }} />}
      </span>} />
  );
}

/** A due day saved when the field is left, so a year typed digit by digit is not saved along the way. */
function DueDay({ label, value, onSave }: { label: string; value: string | null; onSave: (due: string | null) => void }) {
  const [draft, setDraft] = useState(value ?? '');
  const [prev, setPrev] = useState(value);
  if (prev !== value) { setPrev(value); setDraft(value ?? ''); }
  const commit = () => {
    const next = draft || null;
    if (next === value) return;
    if (next && Number(next.slice(0, 4)) < 1900) { setDraft(value ?? ''); return; }
    onSave(next);
  };
  return <input className="mu-input" type="date" aria-label={label} value={draft} onChange={(e) => setDraft(e.target.value)} onBlur={commit} onKeyDown={(e) => { if (e.key === 'Enter') commit(); }} />;
}

export function PollView({ channel }: { channel: Channel }) {
  const query = usePolls(channel.id);
  const qc = useQueryClient();
  const me = useMeFor(channel.id).data;
  const moderator = canManageStructure(useCommunities().data?.find((c) => c.id === channel.communityId));
  const [creating, setCreating] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  /** A poll change; a refusal (closed, archived, not allowed) shows in the server's words. */
  const run = async (change: () => Promise<unknown>) => {
    try { await change(); setProblem(null); } catch (e) { setProblem(problemOf(e)); }
    await qc.invalidateQueries({ queryKey: qk.polls(channel.id) });
  };
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: 12, gap: 10 }}>
      <div style={{ display: 'flex', justifyContent: 'flex-end' }}>{!creating && <Button icon={Plus} onClick={() => setCreating(true)}>New poll</Button>}</div>
      {creating && <NewPoll channelId={channel.id} onDone={() => { setCreating(false); void qc.invalidateQueries({ queryKey: qk.polls(channel.id) }); }} />}
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <QueryState query={query} isEmpty={(polls) => !polls.length} empty={{ title: 'No polls yet', body: 'Ask the community something with New poll.' }}>{(polls) => <>{polls.map((p) => {
        const mine = moderator || (!!me && p.authorId === me.id);
        return (
          <fieldset key={p.id} style={{ border: '1px solid var(--mu-line)', borderRadius: 5, padding: '10px 12px', maxWidth: 520 }}>
            <legend style={{ fontWeight: 600, padding: '0 4px' }}>{p.question}</legend>
            {p.options.map((o, i) => {
              const pct = p.totalVotes ? Math.round((o.votes * 100) / p.totalVotes) : 0;
              const chosen = p.myVote === i;
              return (
                <button key={o.label} type="button" aria-pressed={chosen} disabled={p.closed} aria-label={`${o.label}, ${o.votes} ${o.votes === 1 ? 'vote' : 'votes'}, ${pct}%${chosen ? ', your vote' : ''}`}
                  onClick={() => void run(() => services().collaboration.vote(p.id, chosen ? null : i))}
                  style={{ position: 'relative', display: 'flex', width: '100%', height: 30, marginTop: 5, alignItems: 'center', padding: '0 10px', border: `1px solid ${chosen ? 'var(--mu-accent)' : 'var(--mu-line-2)'}`, borderRadius: 4, background: 'var(--mu-bg-0)', overflow: 'hidden' }}>
                  <span aria-hidden style={{ position: 'absolute', inset: 0, width: `${pct}%`, background: chosen ? 'var(--mu-accent-soft)' : 'var(--mu-bg-3)' }} />
                  <span style={{ position: 'relative', flex: 1, textAlign: 'left' }}>{o.label}</span><span className="mu-mono" style={{ position: 'relative', fontSize: 11.5 }}>{pct}%</span>
                </button>
              );
            })}
            <div style={{ display: 'flex', gap: 6, alignItems: 'center', marginTop: 8, fontSize: 12, color: 'var(--mu-text-3)' }}>
              <span style={{ flex: 1 }}>{p.totalVotes} {p.totalVotes === 1 ? 'vote' : 'votes'} · {p.closed ? 'Closed' : p.closesAt ? `Closes ${formatDateTime(p.closesAt)}` : 'Open'}{!p.closed && p.myVote !== null && ' · click your choice again to withdraw'}</span>
              {mine && !p.closed && <Button variant="ghost" onClick={() => void run(() => services().collaboration.closePoll(p.id))}>Close poll</Button>}
              {mine && <Button variant="ghost" onClick={() => { if (window.confirm(`Delete the poll “${p.question}”?`)) void run(() => services().collaboration.deletePoll(p.id)); }}>Delete poll</Button>}
            </div>
          </fieldset>
        );
      })}</>}</QueryState>
    </div>
  );
}

/** A new poll: question, 2–10 options (one per line), and an optional closing time. */
function NewPoll({ channelId, onDone }: { channelId: string; onDone: () => void }) {
  const [form, setForm] = useState({ question: '', options: '', closes: '' });
  const [problem, setProblem] = useState<string | null>(null);
  const submit = async () => {
    const options = form.options.split('\n').map((o) => o.trim()).filter(Boolean);
    if (options.length < 2) { setProblem('Give at least two options, one per line.'); return; }
    try {
      await services().collaboration.createPoll(channelId, { question: form.question.trim(), options, closesAt: form.closes ? new Date(form.closes).toISOString() : null });
      onDone();
    } catch (e) {
      setProblem(problemOf(e));
    }
  };
  return (
    <form style={{ display: 'grid', gap: 8, maxWidth: 520, border: '1px solid var(--mu-line)', borderRadius: 5, padding: 12 }} onSubmit={(e) => { e.preventDefault(); void submit(); }}>
      <label style={{ display: 'grid', gap: 4, fontSize: 12, fontWeight: 600 }}>Question<input className="mu-input" required maxLength={300} value={form.question} onChange={(e) => setForm({ ...form, question: e.target.value })} /></label>
      <label style={{ display: 'grid', gap: 4, fontSize: 12, fontWeight: 600 }}>Options, one per line<textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={4} value={form.options} onChange={(e) => setForm({ ...form, options: e.target.value })} /></label>
      <label style={{ display: 'grid', gap: 4, fontSize: 12, fontWeight: 600 }}>Closes (optional, your time)<input className="mu-input" type="datetime-local" value={form.closes} onChange={(e) => setForm({ ...form, closes: e.target.value })} /></label>
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <div style={{ display: 'flex', gap: 8 }}><Button variant="primary" type="submit">Create poll</Button><Button variant="ghost" onClick={onDone}>Cancel</Button></div>
    </form>
  );
}


