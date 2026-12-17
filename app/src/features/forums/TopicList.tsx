import { useEffect, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Lock, Pin, Plus } from 'lucide-react';
import type { Channel, ForumTopic, Id } from '@/types/models';
import { services } from '@/services/container';
import { useTopics, useUsers } from '@/hooks/queries';
import { Avatar, Button, Chip } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { formatDateTime } from '@/lib/dates';
import { useUi, type UiState } from '@/stores/uiStore';
import { Pager, POSTS_PER_PAGE } from './Pages';
import { TopicPage } from './TopicPage';
import { ForumCrumbs } from './Crumbs';

export { POSTS_PER_PAGE };
const pagesOf = (posts: number) => Math.max(1, Math.ceil(posts / POSTS_PER_PAGE));

/** "Jun", "Jun and Ana", "Jun, Ana and 12 others": the latest repliers by name, then how many more replied. */
export function repliersLine(names: string[], count: number): string {
  const shown = names.slice(0, 2);
  const others = count - shown.length;
  if (others > 0) return `${shown.join(', ')} and ${others} ${others === 1 ? 'other' : 'others'}`;
  return shown.length > 1 ? `${shown[0]} and ${shown[1]}` : shown[0] ?? '';
}

/** How long a post handed over by a link or a notification waits for its forum to show it. */
const FOCUS_TTL_MS = 15_000;

/** `seq` tells each opening apart, so a second link into the topic already open starts it afresh. */
interface Open { threadId: Id; page: number; focusPost?: number; seq?: number }

/**
 * A forum channel as a classic forum's topic list: topic cards, pinned ones on top, numbered pages,
 * and tag chips. Opening a topic shows it in the same panel.
 */
export function TopicList({ channel }: { channel: Channel }) {
  const [page, setPage] = useState(1);
  // The server filters by tag across every page; the chips are every tag the forum uses.
  const [tag, setTag] = useState<string | null>(null);
  const [open, setOpen] = useState<Open | null>(null);
  const [composing, setComposing] = useState(false);
  const query = useTopics(channel.id, page, tag);
  const topics = query.data?.items ?? [];
  // A page past the end (topics deleted meanwhile): show the last one. Only this page's own answer counts.
  const listedPages = query.isPlaceholderData ? undefined : query.data?.pageCount;
  if (listedPages && page > listedPages) setPage(listedPages);
  const people = useUsers([...new Set(topics.flatMap((t) => [t.authorId, t.lastPosterId, ...t.recentRepliers.slice(0, 3)].filter((id): id is Id => !!id)))]).data ?? [];
  const nameOf = (id: Id | null) => (id ? people.find((u) => u.id === id)?.displayName ?? 'Someone' : 'Deleted account');
  const filter = (next: string | null) => { setTag(next); setPage(1); };
  // A post opened from a link or a notification: this forum's, so show its topic page here (now, or when it comes).
  useEffect(() => {
    const take = (focus: UiState['forumFocus']) => {
      if (focus?.channelId !== channel.id) return;
      useUi.getState().set({ forumFocus: null });
      // Left over from a link that never reached its forum: don't jump there now.
      if (Date.now() - focus.at > FOCUS_TTL_MS) return;
      setComposing(false);
      setOpen((was) => ({ threadId: focus.threadId, page: focus.page, focusPost: focus.postNumber, seq: (was?.seq ?? 0) + 1 }));
    };
    take(useUi.getState().forumFocus);
    return useUi.subscribe((s) => take(s.forumFocus));
  }, [channel.id]);

  if (open) return <TopicPage key={`${open.threadId} ${open.page} ${open.seq ?? 0}`} threadId={open.threadId} channel={channel} page={open.page} focusPost={open.focusPost} onBack={() => setOpen(null)} />;
  if (composing) return <NewTopic channelId={channel.id} onDone={(id) => { setComposing(false); if (id) setOpen({ threadId: id, page: 1 }); }} />;

  const openTopic = (t: ForumTopic, at?: number) => setOpen(at !== undefined ? { threadId: t.id, page: at }
    : t.firstUnreadPage && t.firstUnreadNumber ? { threadId: t.id, page: t.firstUnreadPage, focusPost: t.firstUnreadNumber } : { threadId: t.id, page: 1 });
  const card = (t: ForumTopic) => {
    const pageCount = pagesOf(t.replyCount + 1);
    return (
      <article key={t.id} aria-label={t.title} className="mu-topic-card">
        <Avatar name={nameOf(t.authorId)} size={34} />
        <div style={{ flex: 1, minWidth: 0 }}>
          <div>
            {t.unread && <span className="mu-unread-dot"><span className="mu-sr-only">New posts</span></span>}
            {t.locked && <Lock size={13} aria-label="Locked" style={{ marginRight: 4, verticalAlign: '-2px' }} />}
            <button type="button" className="mu-topic-title" data-unread={t.unread || undefined} onClick={() => openTopic(t)}>{t.title}</button>
            {t.tags.map((x) => <span key={x} className="mu-tag" style={{ marginLeft: 4 }}>{x}</span>)}
          </div>
          {t.preview && <div className="mu-topic-preview">{t.preview}</div>}
          {t.replierCount > 0 && <div className="mu-topic-repliers">
            {t.recentRepliers.slice(0, 3).map((id) => <Avatar key={id} name={nameOf(id)} size={18} />)}
            <span>{repliersLine(t.recentRepliers.slice(0, 2).map(nameOf), t.replierCount)}</span>
          </div>}
        </div>
        <div className="mu-topic-side">
          <div><b>{t.replyCount}</b> {t.replyCount === 1 ? 'reply' : 'replies'}</div>
          <div className="mu-topic-meta">{nameOf(t.lastPosterId)} · {formatDateTime(t.lastActivityAt)}</div>
          {pageCount > 1 && <div className="mu-topic-meta">Pages {Array.from({ length: pageCount }, (_, i) => i + 1).map((n) =>
            <button key={n} type="button" className="mu-link-button" aria-label={`Page ${n} of this topic`} onClick={() => openTopic(t, n)}>{n}</button>)}</div>}
        </div>
      </article>
    );
  };
  const newTopic = <Button icon={Plus} variant="primary" onClick={() => setComposing(true)}>New topic</Button>;
  return (
    <div className="mu-panel">
      <div style={{ padding: '8px 12px 0' }}>
        <ForumCrumbs channel={channel} />
        <div style={{ display: 'flex', gap: 6, alignItems: 'center', flexWrap: 'wrap', padding: '4px 0 8px' }}>
          <h2 style={{ fontSize: 15, margin: '0 6px 0 0' }}>{channel.name}</h2>
          {!!query.data?.tags.length && <>
            <Chip pressed={!tag} onClick={() => filter(null)}>All</Chip>
            {query.data.tags.map((x) => <Chip key={x} pressed={tag === x} onClick={() => filter(x)}>{x}</Chip>)}
          </>}
          <span style={{ flex: 1 }} />{newTopic}
        </div>
      </div>
      <div className="mu-panel-scroll" style={{ padding: '0 12px 12px' }}>
        <QueryState query={query} isEmpty={(l) => !l.items.length && !tag} empty={{ title: 'No topics yet', body: 'Start a topic for questions, guides and bug reports.', action: newTopic }}>
          {(listed) => {
            const pinned = listed.items.filter((t) => t.pinned);
            const rest = listed.items.filter((t) => !t.pinned);
            return <>
              {pinned.length > 0 && <section aria-labelledby={`${channel.id}-pinned`}>
                <h3 id={`${channel.id}-pinned`} className="mu-section-label"><Pin size={12} aria-hidden /> Pinned</h3>
                {pinned.map(card)}
              </section>}
              <section aria-labelledby={`${channel.id}-topics`}>
                <h3 id={`${channel.id}-topics`} className="mu-section-label">Topics</h3>
                {rest.map(card)}
                {!listed.items.length && <StateMessage title="No topics with this tag" body="Pick another tag, or All." />}
              </section>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 8 }}>
                <span style={{ fontSize: 12, color: 'var(--mu-text-3)' }}>{listed.total} {listed.total === 1 ? 'topic' : 'topics'}</span>
                <span style={{ flex: 1 }} />
                <Pager page={listed.page} count={listed.pageCount} onPage={setPage} />
              </div>
            </>;
          }}
        </QueryState>
      </div>
    </div>
  );
}

/** Starting a topic: a title, up to five tags and the opening post (Markdown). */
function NewTopic({ channelId, onDone }: { channelId: string; onDone: (threadId: string | null) => void }) {
  const qc = useQueryClient();
  const [form, setForm] = useState({ title: '', tags: '', body: '' });
  const [error, setError] = useState<string | null>(null);
  const submit = async () => {
    try {
      const t = await services().collaboration.createThread(channelId, { title: form.title, tags: form.tags.split(',').map((s) => s.trim()).filter(Boolean), body: form.body });
      await qc.invalidateQueries({ queryKey: ['topics', channelId] });
      onDone(t.id);
    } catch (e) { setError((e as Error).message); }
  };
  return (
    <form className="mu-panel mu-panel-scroll" style={{ padding: 16, gap: 10, maxWidth: 680 }} onSubmit={(e) => { e.preventDefault(); void submit(); }}>
      <h2 style={{ margin: 0, fontSize: 16 }}>New topic</h2>
      <input className="mu-input" aria-label="Title" placeholder="Title" required value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} />
      <input className="mu-input" aria-label="Tags, comma separated" placeholder="Tags, comma separated" value={form.tags} onChange={(e) => setForm({ ...form, tags: e.target.value })} />
      <textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={8} aria-label="Opening post" placeholder="Opening post. Markdown supported." value={form.body} onChange={(e) => setForm({ ...form, body: e.target.value })} />
      {error && <p role="alert" className="mu-error-text">{error}</p>}
      <div style={{ display: 'flex', gap: 8 }}><Button variant="primary" type="submit">Post topic</Button><Button variant="ghost" onClick={() => onDone(null)}>Cancel</Button></div>
    </form>
  );
}
