import { Fragment, useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Bold, Code, EyeOff, Italic, Link2, Lock, LockOpen, Pencil, Pin, Quote, Reply, TextQuote, Trash2 } from 'lucide-react';
import type { Channel, ForumPost, Id } from '@/types/models';
import { services } from '@/services/container';
import { useCommunities, useMeFor, useTopicPage, useUsers } from '@/hooks/queries';
import { quoteFor, renderMessage } from '@/features/messaging/markup';
import { AttachmentList } from '@/features/messaging/Attachments';
import { useEmoteImages } from '@/features/messaging/emotes';
import { canManageStructure } from '@/features/communities/StructureDialogs';
import { Avatar, Button, IconButton } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { useUi } from '@/stores/uiStore';
import { postLink } from '@/lib/channelLink';
import { formatDateTime } from '@/lib/dates';
import { problemOf } from '@/lib/problem';
import { Pager, POSTS_PER_PAGE } from './Pages';
import { ForumCrumbs } from './Crumbs';
import { applyFormat, type Format } from './compose';

export interface TopicPageProps {
  threadId: Id;
  channel: Channel;
  /** The page to open (from 1). */
  page: number;
  /** The post number to scroll to, if any. */
  focusPost?: number;
  onBack: () => void;
}

const joined = new Intl.DateTimeFormat(undefined, { month: 'short', year: 'numeric' });
const TOOLS: { format: Format; label: string; icon: typeof Bold }[] = [
  { format: 'bold', label: 'Bold', icon: Bold }, { format: 'italic', label: 'Italic', icon: Italic }, { format: 'quote', label: 'Block quote', icon: TextQuote },
  { format: 'link', label: 'Link', icon: Link2 }, { format: 'code', label: 'Code', icon: Code }, { format: 'spoiler', label: 'Spoiler', icon: EyeOff },
];

/** A spoiler shows its text when clicked, or on Enter or Space when focused. */
function revealSpoiler(e: MouseEvent<HTMLElement> | KeyboardEvent<HTMLElement>) {
  if ('key' in e && e.key !== 'Enter' && e.key !== ' ') return;
  const spoiler = (e.target as HTMLElement).closest('.mu-spoiler');
  if (!spoiler) return;
  e.preventDefault();
  spoiler.classList.add('mu-spoiler-shown');
}

/**
 * One topic as a classic forum shows it, a page of 20 posts at a time: a strip over each post with its author, their
 * post count and join date, and the post's number (a permalink); a line for each removed post; Quote; and a reply
 * box with a Markdown toolbar. Viewing a page marks the topic read up to its last post.
 */
export function TopicPage({ threadId, channel, page: firstPage, focusPost, onBack }: TopicPageProps) {
  const [page, setPage] = useState(firstPage);
  const query = useTopicPage(threadId, page);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const me = useMeFor(channel.id).data;
  const moderator = canManageStructure(useCommunities().data?.find((c) => c.id === channel.communityId));
  const shown = query.data && !query.isPlaceholderData ? query.data : undefined;
  const people = useUsers([...new Set(query.data?.posts.flatMap((p) => (p.authorId ? [p.authorId] : [])) ?? [])]).data ?? [];
  const nameOf = (id: Id | null) => (id ? people.find((u) => u.id === id)?.displayName ?? 'Someone' : 'Deleted account');
  const emotes = useEmoteImages(channel.communityId);
  const opts = { meHandle: me?.handle ?? '', emotes, forumTags: true };
  const [editing, setEditing] = useState<{ title: string; tags: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [text, setText] = useState('');
  const [replyTo, setReplyTo] = useState<ForumPost | null>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const refresh = () => Promise.all([
    qc.invalidateQueries({ queryKey: ['topicPage', threadId] }),
    qc.invalidateQueries({ queryKey: ['topics', channel.id] }),
    qc.invalidateQueries({ queryKey: ['forumSummaries'] }),
  ]);

  // Reading: once a page is on screen, the topic is read up to its highest post.
  const readUpTo = useRef(0);
  const highest = shown?.posts.at(-1)?.number ?? 0;
  // A failed attempt is tried again a little later, a few times.
  const [readTries, setReadTries] = useState(0);
  useEffect(() => {
    if (!highest || highest <= readUpTo.current) return;
    const before = readUpTo.current;
    readUpTo.current = highest;
    void services().collaboration.markTopicRead(threadId, highest).then(
      () => Promise.all([qc.invalidateQueries({ queryKey: ['topics', channel.id] }), qc.invalidateQueries({ queryKey: ['forumSummaries'] })]),
      () => {
        if (readUpTo.current === highest) readUpTo.current = before;
        if (readTries < 3) setTimeout(() => setReadTries((n) => n + 1), 2000 * (readTries + 1));
      },
    );
  }, [highest, threadId, channel.id, qc, readTries]);

  // A page past the end (posts removed since the link was made): show the last one.
  // Only this page's own answer counts: while it loads, the page before it is still on screen.
  const pageCount = query.isPlaceholderData ? undefined : query.data?.pageCount;
  if (pageCount && page > pageCount) setPage(pageCount);

  // Opened at a post (a link, a notification, the first unread) or just replied: scroll that post into view
  // once its page is shown.
  const [target, setTarget] = useState(focusPost);
  const scrolledTo = useRef<number | null>(null);
  useEffect(() => {
    if (!target || !shown || scrolledTo.current === target) return;
    const article = list.current?.querySelector(`[data-number="${target}"]`);
    if (!article) return;
    scrolledTo.current = target;
    article.scrollIntoView({ block: 'start' });
  }, [target, shown]);

  const change = async (patch: Parameters<ReturnType<typeof services>['collaboration']['updateThread']>[1]) => {
    try {
      await services().collaboration.updateThread(threadId, patch);
      setError(null);
      // Pinning or locking leaves a title edit in progress open.
      if (patch.title !== undefined || patch.tags !== undefined) setEditing(null);
      await refresh();
    } catch (e) { setError(problemOf(e)); }
  };
  const remove = async () => {
    if (!window.confirm('Delete this topic and every post in it?')) return;
    try {
      await services().collaboration.deleteThread(threadId);
      await Promise.all([qc.invalidateQueries({ queryKey: ['topics', channel.id] }), qc.invalidateQueries({ queryKey: ['forumSummaries'] })]);
      onBack();
    } catch (e) { setError(problemOf(e)); }
  };
  /** Puts text into the reply box, selects `start..end` and focuses it. */
  const fill = (value: string, start: number, end: number) => {
    setText(value);
    requestAnimationFrame(() => { box.current?.focus(); box.current?.setSelectionRange(start, end); });
  };
  const format = (f: Format) => {
    const el = box.current;
    if (!el) return;
    const next = applyFormat(text, el.selectionStart, el.selectionEnd, f);
    fill(next.value, next.start, next.end);
  };
  const quote = (p: ForumPost) => {
    const block = quoteFor({ body: p.body, authorName: nameOf(p.authorId), number: p.number });
    const value = text && !text.endsWith('\n') ? `${text}\n\n${block}` : text + block;
    setText(value);
    box.current?.focus();
    requestAnimationFrame(() => box.current?.setSelectionRange(value.length, value.length));
  };
  const send = async () => {
    try {
      const posted = await services().collaboration.reply(threadId, text, replyTo ? { replyToId: replyTo.id, markup: 'markdown' } : { markup: 'markdown' });
      setText(''); setReplyTo(null); setError(null);
      // Its page by position: removed posts leave gaps in the numbers. If the server can't say, the last page.
      const at = await services().collaboration.locatePost(posted.id).catch(() => null);
      setPage(at?.page ?? Math.ceil(((query.data?.total ?? 0) + 1) / POSTS_PER_PAGE));
      setTarget(posted.number);
      await refresh();
    } catch (e) { setError(problemOf(e)); }
  };
  const copyLink = (p: ForumPost) => {
    void navigator.clipboard.writeText(postLink(channel.id, p.id, window.location.origin)).then(() => toast('Link copied'), () => toast("Couldn't copy the link"));
  };

  return (
    <div className="mu-panel">
      <div style={{ padding: '8px 12px 0' }}><ForumCrumbs channel={channel} onForum={onBack} topic={query.data?.thread.title} /></div>
      <QueryState query={query}>
        {({ thread, posts, authors, previousNumber, pageCount }) => {
          const mine = !!me && thread.authorId === me.id;
          const mayReply = !thread.locked || moderator;
          const pager = <Pager page={page} count={pageCount} onPage={(n) => { setTarget(undefined); setPage(n); }} />;
          return <>
            <div className="mu-topic-head">
              <h2>{thread.title}</h2>
              {thread.tags.map((t) => <span key={t} className="mu-tag">{t}</span>)}
              {thread.locked && <span className="mu-tag" style={{ color: 'var(--mu-text-3)', display: 'inline-flex', gap: 3, alignItems: 'center' }}><Lock size={11} aria-hidden />Locked</span>}
              {(moderator || mine) && <IconButton icon={Pencil} label="Edit topic" onClick={() => setEditing({ title: thread.title, tags: thread.tags.join(', ') })} />}
              {moderator && <IconButton icon={Pin} label={thread.pinned ? 'Unpin topic' : 'Pin topic'} onClick={() => void change({ pinned: !thread.pinned })} />}
              {moderator && <IconButton icon={thread.locked ? LockOpen : Lock} label={thread.locked ? 'Unlock topic' : 'Lock topic'} onClick={() => void change({ locked: !thread.locked })} />}
              {(moderator || mine) && <IconButton icon={Trash2} label="Delete topic" onClick={() => void remove()} />}
              <span style={{ flex: 1 }} />{pager}
            </div>
            {editing && (
              <form className="mu-topic-edit" onSubmit={(e) => { e.preventDefault(); void change({ title: editing.title, tags: editing.tags.split(',').map((t) => t.trim()).filter(Boolean) }); }}>
                <input className="mu-input" style={{ flex: 2, minWidth: 160 }} aria-label="Topic title" required maxLength={120} value={editing.title} onChange={(e) => setEditing({ ...editing, title: e.target.value })} />
                <input className="mu-input" style={{ flex: 1, minWidth: 120 }} aria-label="Topic tags, comma separated" value={editing.tags} onChange={(e) => setEditing({ ...editing, tags: e.target.value })} />
                <Button variant="primary" type="submit">Save</Button><Button variant="ghost" onClick={() => setEditing(null)}>Cancel</Button>
              </form>
            )}
            <div ref={list} className="mu-panel-scroll" style={{ padding: '0 12px 12px' }} onClick={revealSpoiler} onKeyDown={revealSpoiler}>
              {posts.map((p, i) => {
                const author = nameOf(p.authorId);
                const stats = p.authorId ? authors[p.authorId] : undefined;
                const previous = i === 0 ? previousNumber : posts[i - 1]?.number;
                const gap = previous == null ? [] : Array.from({ length: Math.max(0, p.number - previous - 1) }, (_, k) => previous + k + 1);
                return (
                  <Fragment key={p.id}>
                    {gap.map((n) => <div key={`gone${n}`} className="mu-post-removed">Post #{n} removed</div>)}
                    <article aria-label={`Post #${p.number} by ${author}`} data-number={p.number} className="mu-post">
                      <div className="mu-post-strip">
                        <Avatar name={author} size={32} />
                        <div style={{ flex: 1, minWidth: 0 }}>
                          <strong>{author}</strong>
                          {stats && <div className="mu-topic-meta">{stats.postCount} {stats.postCount === 1 ? 'post' : 'posts'}{stats.joinedAt ? ` · joined ${joined.format(new Date(stats.joinedAt))}` : ''}</div>}
                        </div>
                        <span className="mu-topic-meta">{formatDateTime(p.createdAt)}{p.editedAt ? ' · edited' : ''} · </span>
                        <button type="button" className="mu-link-button" aria-label={`Copy link to post #${p.number}`} title="Copy link to this post" onClick={() => copyLink(p)}>#{p.number}</button>
                      </div>
                      <div className="mu-post-body">
                        <div className="mu-prose" dangerouslySetInnerHTML={{ __html: renderMessage(p.body, p.markup, opts) }} />
                        <AttachmentList attachments={p.attachments ?? []} from={p} />
                        {mayReply && <div className="mu-post-actions">
                          <Button icon={Quote} variant="ghost" onClick={() => quote(p)}>Quote</Button>
                          <Button icon={Reply} variant="ghost" onClick={() => { setReplyTo(p); box.current?.focus(); }}>Reply</Button>
                        </div>}
                      </div>
                    </article>
                  </Fragment>
                );
              })}
              <div style={{ display: 'flex', justifyContent: 'flex-end', marginTop: 8 }}>{pager}</div>
            </div>
            {error && !mayReply && <p role="alert" className="mu-error-text" style={{ padding: '6px 12px', fontSize: 12 }}>{error}</p>}
            {!mayReply ? <p role="note" className="mu-topic-closed">Moderators locked this topic. Replies are closed.</p> : (
              <form className="mu-reply-box" onSubmit={(e) => { e.preventDefault(); void send(); }}>
                {thread.locked && <span role="note" style={{ fontSize: 12, color: 'var(--mu-text-3)', display: 'inline-flex', gap: 4, alignItems: 'center' }}><Lock size={12} aria-hidden />Locked: only moderators can reply.</span>}
                {replyTo && <span style={{ fontSize: 12, color: 'var(--mu-text-2)' }}>Replying to post #{replyTo.number} · <button type="button" className="mu-chip" onClick={() => setReplyTo(null)}>cancel</button></span>}
                <div role="toolbar" aria-label="Formatting" className="mu-reply-tools">
                  {TOOLS.map((t) => <IconButton key={t.format} icon={t.icon} label={t.label} onClick={() => format(t.format)} />)}
                </div>
                <textarea ref={box} className="mu-input" style={{ height: 'auto', padding: 8 }} rows={4} aria-label="Write a reply" placeholder="Write a reply. Markdown supported." value={text} onChange={(e) => setText(e.target.value)} />
                {error && <p role="alert" className="mu-error-text" style={{ fontSize: 12 }}>{error}</p>}
                <div><Button variant="primary" type="submit" disabled={!text.trim()}>Post reply</Button></div>
              </form>
            )}
          </>;
        }}
      </QueryState>
    </div>
  );
}
