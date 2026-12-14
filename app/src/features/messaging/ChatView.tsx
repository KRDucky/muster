import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Bold, Code, Forward, Italic, Paperclip, Pencil, Pin, Reply, Search, SmilePlus, Trash2, X } from 'lucide-react';
import type { Attachment, Channel, Message } from '@/types/models';
import { services } from '@/services/container';
import { qk, searchText, useCapabilities, useMeFor, useMessageSearch, useMessages, useUsers } from '@/hooks/queries';
import { originOf } from '@/services/http/scopedId';
import { isUsable } from '@/stores/serverStore';
import { offersFeature } from '@/types/capabilities';
import { useTyping } from '@/stores/typingStore';
import { ApiError } from '@/services/http/client';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, avatarColor, Button, IconButton } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { mentionsMe, renderMessage } from './markup';
import { useDraft } from './useDraft';
import { AttachmentList, PendingFiles } from './Attachments';
import { EmotePicker, useEmoteImages } from './emotes';

/** The server takes at most this many files with one message (API.md "Files and attachments"). */
const MAX_FILES = 10;
/** The server's limit on a message body, in characters (code points, not UTF-16 units). */
const MAX_BODY = 4000;
/** The counter shows from here on. */
const COUNT_FROM = 3500;
const charCount = (text: string) => [...text].length;

const focusSearch = (input: HTMLInputElement | null) => { input?.focus(); };
const time = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
/** The server's reason: the refused field's own message when it names one (e.g. a body over 4000 characters). */
const reasonOf = (e: unknown) => {
  const fields = e instanceof ApiError && e.fields ? Object.values(e.fields) : [];
  return fields.length ? fields.join(' ') : (e as Error).message;
};
/** Searches wait this long after the last keystroke. */
const SEARCH_WAIT_MS = 300;

/** `value`, once it has stopped changing for `ms`. */
function useDebounced<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(timer);
  }, [value, ms]);
  return settled;
}

/** At most one "I am typing" call per this long (API.md "Typing"). */
const TYPING_EVERY_MS = 3_000;
const MARK_READ_EVERY_MS = 1_000;

/** "Bob is typing…", "Ana and Bob are typing…", "Several people are typing…". */
function typingLine(names: string[]): string | null {
  if (names.length === 0) return null;
  if (names.length === 1) return `${names[0]} is typing…`;
  if (names.length === 2) return `${names[0]} and ${names[1]} are typing…`;
  return 'Several people are typing…';
}

/** Who is typing in the channel, re-checked every second while anyone is; expired indicators are dropped. */
function useTypingIn(channelId: string): string[] {
  const byChannel = useTyping((s) => s.byChannel[channelId]);
  const [now, setNow] = useState(() => Date.now());
  const active = Object.keys(byChannel ?? {}).length > 0;
  useEffect(() => {
    if (!active) return;
    const timer = setInterval(() => { useTyping.getState().prune(); setNow(Date.now()); }, 1_000);
    return () => clearInterval(timer);
  }, [active]);
  return useTyping.getState().typingIn(channelId, Math.max(now, Date.now()));
}

/** Text channels, DMs and group DMs. One implementation, any number of panel instances. */
export function ChatView({ channel }: { channel: Channel }) {
  const query = useMessages(channel.id);
  const me = useMeFor(channel.id).data;

  const compact = useSettings((s) => s.compactConversations);
  const toast = useUi((s) => s.toast);
  const qc = useQueryClient();
  const [draft, setDraft] = useDraft(channel.id);
  const [replyTo, setReplyTo] = useState<Message | null>(null);
  const [editing, setEditing] = useState<Message | null>(null);
  const [q, setQ] = useState<string | null>(null);
  const [pending, setPendingState] = useState<Attachment[]>([]);
  const [uploading, setUploading] = useState(0);
  // Files attached or still uploading, counted at once: picks in quick succession see each other.
  const pendingNow = useRef<Attachment[]>([]);
  const inFlight = useRef(0);
  const setPending = (next: (list: Attachment[]) => Attachment[]) => { pendingNow.current = next(pendingNow.current); setPendingState(pendingNow.current); };
  // One key per message until the server has it: a resend after a lost answer is not posted twice.
  const sendKey = useRef<{ key: string; of: string } | null>(null);
  const filePicker = useRef<HTMLInputElement>(null);
  const caps = useCapabilities(originOf(channel.id)).data;
  const canAttach = offersFeature(caps, 'files');
  const canEmote = !!channel.communityId && offersFeature(caps, 'emotes');
  const emotes = useEmoteImages(canEmote ? channel.communityId : null);
  const refresh = () => qc.invalidateQueries({ queryKey: qk.messages(channel.id) });
  /** Runs a message action; a refusal shows the server's reason instead of failing silently. */
  const act = (run: () => Promise<unknown>) => { void run().then(refresh, (e: unknown) => toast(reasonOf(e))); };
  const search = useMessageSearch(channel.id, useDebounced(q ?? '', SEARCH_WAIT_MS));
  // Names for every author on screen: loaded pages and search results (which may be older).
  const authorIds = useMemo(() => [...new Set([...(query.data?.items ?? []), ...(search.data ?? [])].flatMap((m) => (m.authorId ? [m.authorId] : [])))], [query.data, search.data]);
  const typingIds = useTypingIn(channel.id);
  const users = useUsers([...new Set([...authorIds, ...typingIds])]).data ?? [];
  const nameOf = (id: string | null) => (id ? users.find((u) => u.id === id)?.displayName ?? id : 'Deleted account');
  /** A webhook or automation posts under its own name; a deleted account under "Deleted account". */
  const authorOf = (m: Message) => m.authorName ?? nameOf(m.authorId);
  const searchProblem = q === null ? null : (() => { const t = searchText(q); return 'problem' in t ? t.problem : null; })();
  const searching = q !== null && searchProblem === null;

  // Reading the newest message moves my read position (unread counts elsewhere clear), now or when the tab is seen again.
  const newestId = query.data?.items.at(-1)?.id;
  // A failure is said once per channel: every new message would otherwise repeat it.
  const readFailed = useRef<string | null>(null);
  // At most one read per second while a busy channel scrolls; a trailing one marks the last message.
  const lastRead = useRef(0);
  const trailingRead = useRef<{ timer: ReturnType<typeof setTimeout>; send: (leaving?: boolean) => void } | null>(null);
  // Leaving the channel sends a read still waiting, so the last message seen is marked; not when its server
  // signed me out (the gate closing unmounts the chat), which would only fail.
  useEffect(() => () => {
    const waiting = trailingRead.current;
    // Gone either way: a read skipped now must never go out for this channel later.
    trailingRead.current = null;
    if (!waiting) return;
    clearTimeout(waiting.timer);
    const origin = originOf(channel.id);
    if (!origin || isUsable(services().servers.state(origin))) waiting.send(true);
  }, [channel.id]);
  useEffect(() => {
    if (!newestId) return undefined;
    const send = (leaving = false) => {
      // The server marks its newest message: never while hidden, when it may be one I have not seen. The read
      // stays waiting: seeing the tab again sends it, and so does leaving unless a message came while hidden.
      if (!leaving && document.visibilityState === 'hidden') return;
      trailingRead.current = null;
      lastRead.current = Date.now();
      services().communities.markRead(channel.id).then(() => { readFailed.current = null; }, (error: unknown) => {
        if (readFailed.current === channel.id) return;
        readFailed.current = channel.id;
        useUi.getState().toast(`Couldn't mark #${channel.name} as read: ${error instanceof Error ? error.message : 'try again later'}`);
      });
    };
    const markRead = () => {
      if (document.visibilityState === 'hidden') return;
      const wait = lastRead.current + MARK_READ_EVERY_MS - Date.now();
      if (trailingRead.current) clearTimeout(trailingRead.current.timer);
      if (wait <= 0) send();
      else trailingRead.current = { timer: setTimeout(send, wait), send };
    };
    // A message arrived while hidden: a waiting read would mark it too (the server marks its newest), so it must
    // not go on leaving; seeing the tab again marks what is then seen.
    if (document.visibilityState === 'hidden' && trailingRead.current) { clearTimeout(trailingRead.current.timer); trailingRead.current = null; }
    markRead();
    document.addEventListener('visibilitychange', markRead);
    return () => document.removeEventListener('visibilitychange', markRead);
  }, [newestId, channel.id, channel.name]);

  const lastTyping = useRef(0);
  const onDraft = (value: string) => {
    setDraft(value);
    const now = Date.now();
    // Editing a sent message is not "typing" a new one.
    if (value && !editing && now - lastTyping.current >= TYPING_EVERY_MS) {
      lastTyping.current = now;
      void services().messaging.typing(channel.id).catch(() => undefined);
    }
  };

  /** Uploads at once (the server keeps unsent files a day); a refusal names the file and leaves the rest. */
  const attach = async (chosen: File[]) => {
    const room = Math.max(0, MAX_FILES - pendingNow.current.length - inFlight.current);
    if (chosen.length > room) toast(`At most ${MAX_FILES} files go with one message.`);
    const taken = chosen.slice(0, room);
    inFlight.current += taken.length;
    await Promise.all(taken.map(async (file) => {
      setUploading((n) => n + 1);
      try {
        const uploaded = await services().files.upload(channel.id, file);
        setPending((list) => [...list, uploaded]);
      } catch (e) { toast(`${file.name}: ${reasonOf(e)}`); } finally { inFlight.current -= 1; setUploading((n) => n - 1); }
    }));
    // Uploads count against the community's storage (Administration › Emotes shows it).
    if (taken.length) void qc.invalidateQueries({ queryKey: ['storage'] });
  };

  const tooLong = charCount(draft.trim()) > MAX_BODY;
  const submit = async () => {
    const body = draft.trim();
    const files = editing ? [] : pending;
    // Enter while a file is uploading waits for it, like the Send button; a body over the limit is not sent.
    if (uploading > 0 || (!body && !files.length) || charCount(body) > MAX_BODY) return;
    try {
      if (editing) await services().messaging.edit(editing.id, body);
      else {
        const attachmentIds = files.map((f) => f.id);
        // The same message tried again keeps its key; anything changed is a new message.
        const of = JSON.stringify([body, replyTo?.id ?? null, attachmentIds]);
        if (sendKey.current?.of !== of) sendKey.current = { key: crypto.randomUUID(), of };
        await services().messaging.send(channel.id, body, { replyToId: replyTo?.id, markup: /\[\/?\w+\]/.test(body) ? 'bbcode' : 'markdown', idempotencyKey: sendKey.current.key, ...(files.length ? { attachmentIds } : {}) });
        sendKey.current = null;
      }
      setDraft(''); setReplyTo(null); setEditing(null); if (!editing) setPending(() => []); refresh();
    } catch (e) { toast(reasonOf(e)); }
  };
  const onKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); void submit(); }
    if (e.key === 'Escape') { setEditing(null); setReplyTo(null); }
  };
  const wrap = (token: string) => setDraft(`${draft}${draft && !draft.endsWith(' ') ? ' ' : ''}${token}text${token}`);

  return (
    <div className="mu-panel">
      {q !== null && (
        <div style={{ display: 'flex', gap: 6, alignItems: 'center', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }}>
          <Search size={15} aria-hidden /><input ref={focusSearch} aria-label="Search messages" className="mu-input" style={{ flex: 1, border: 0 }} value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search this conversation" />
          <IconButton icon={X} label="Close search" onClick={() => setQ(null)} />
        </div>
      )}
      {searchProblem && <div role="status" style={{ padding: '6px 14px', fontSize: 12, color: 'var(--mu-text-3)' }}>{searchProblem}</div>}
      <div className="mu-panel-scroll" style={{ display: 'flex', flexDirection: 'column-reverse' }} role="log" aria-live="polite" aria-label={`Messages in ${channel.name}`}>
        <QueryState<{ items: Message[] }>
          query={searching ? { ...search, data: search.data && { items: [...search.data].reverse() } } : query}
          isEmpty={(d) => d.items.length === 0}
          empty={searching ? { title: 'No messages match', body: 'Try other words, or "an exact phrase".' } : { title: 'No messages yet', body: `Start the conversation in ${channel.type === 'text' ? '#' : ''}${channel.name}.` }}>
          {(data) => (
            <div style={{ padding: '8px 0' }}>
              {!searching && query.hasNextPage && (
                <div style={{ display: 'flex', justifyContent: 'center', padding: '4px 0 8px' }}>
                  <Button disabled={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>Load older messages</Button>
                </div>
              )}
              {data.items.map((m, i, arr) => {
                const prev = arr[i - 1];
                // Webhooks, automations and deleted accounts all have no authorId: their names tell them apart.
                const head = !prev || prev.authorId !== m.authorId || prev.authorName !== m.authorName || !!m.replyToId;
                const reply = m.replyToId ? data.items.find((x) => x.id === m.replyToId) : undefined;
                const mention = me ? mentionsMe(m.body, me.handle) : false;
                const author = authorOf(m);
                const body = <span dangerouslySetInnerHTML={{ __html: renderMessage(m.body, m.markup, { meHandle: me?.handle ?? '', emotes }) }} />;
                const edited = m.editedAt && <span style={{ fontSize: 10.5, color: 'var(--mu-text-3)' }}> (edited)</span>;
                const stamp = <time className="mu-mono mu-msg-time" dateTime={m.createdAt}>{time(m.createdAt)}</time>;
                // Both layouts name the author once per run (design 2026-12-12 tidy shell, messages A and B).
                return (
                  <article key={m.id} className="mu-msg" data-layout={compact ? 'compact' : 'cozy'} data-head={head || undefined} data-mention={mention} style={{ background: mention ? 'var(--mu-mention)' : undefined }}>
                    {!compact && <div className="mu-msg-gutter">{head && <Avatar name={author} size={24} />}</div>}
                    <div style={{ flex: 1, minWidth: 0 }}>
                      {reply && <div style={{ fontSize: 11.5, color: 'var(--mu-text-3)' }}><Forward size={12} aria-hidden /> <b>{authorOf(reply)}</b> {reply.body.slice(0, 80)}</div>}
                      {compact ? (
                        <div className="mu-msg-line">
                          {head ? <><Avatar name={author} size={16} /><b style={{ color: avatarColor(author) }}>{author}</b></> : <span className="mu-msg-indent" />}
                          <span className="mu-msg-body">{body}{edited}</span>
                          {m.pinned && <Pin size={12} aria-label="Pinned" />}
                          {stamp}
                        </div>
                      ) : (<>
                        {head && <div className="mu-msg-line"><b style={{ fontWeight: 600 }}>{author}</b>{stamp}{m.pinned && <Pin size={12} aria-label="Pinned" />}</div>}
                        <div className="mu-msg-body">{body}{edited}</div>
                      </>)}
                      <AttachmentList attachments={m.attachments} from={m} />
                      {m.reactions.length > 0 && (
                        <div style={{ display: 'flex', gap: 4, marginTop: 4 }}>
                          {m.reactions.map((r) => <button key={r.emoji} type="button" className="mu-chip" aria-pressed={r.byMe} onClick={() => act(() => services().messaging.setReaction(m.id, r.emoji, !r.byMe))}>{r.emoji} {r.count}</button>)}
                        </div>
                      )}
                      {m.threadReplyCount > 0 && <button type="button" className="mu-btn" data-variant="ghost" style={{ color: 'var(--mu-accent)', padding: 0 }}>{m.threadReplyCount} replies</button>}
                    </div>
                    <div className="mu-msg-tools" role="toolbar" aria-label="Message actions">
                      <IconButton icon={SmilePlus} label="React" onClick={() => act(() => services().messaging.setReaction(m.id, '👍', !m.reactions.find((r) => r.emoji === '👍')?.byMe))} />
                      <IconButton icon={Reply} label="Reply" onClick={() => setReplyTo(m)} />
                      <IconButton icon={Pin} label={m.pinned ? 'Unpin' : 'Pin'} onClick={() => act(() => services().messaging.setPinned(m.id, !m.pinned))} />
                      {m.authorId === me?.id && <IconButton icon={Pencil} label="Edit" onClick={() => { setEditing(m); setDraft(m.body); }} />}
                      {m.authorId === me?.id && <IconButton icon={Trash2} label="Delete" onClick={() => { if (window.confirm('Delete this message for everyone?')) act(() => services().messaging.remove(m.id)); }} />}
                    </div>
                  </article>
                );
              })}
            </div>
          )}
        </QueryState>
      </div>
      <div aria-live="polite" style={{ minHeight: 18, padding: '0 14px', fontSize: 11.5, color: 'var(--mu-text-3)' }}>{typingLine(typingIds.map(nameOf))}</div>
      <div style={{ padding: '0 10px 10px' }}>
        <div style={{ border: '1px solid var(--mu-line-2)', borderRadius: 5, background: 'var(--mu-bg-0)' }}>
          {(replyTo || editing) && (
            <div style={{ display: 'flex', gap: 6, alignItems: 'center', padding: '5px 8px', borderBottom: '1px solid var(--mu-line)', fontSize: 12, color: 'var(--mu-text-2)' }}>
              <span style={{ flex: 1 }}>{editing ? 'Editing message · Esc to cancel' : `Replying to ${authorOf(replyTo!)}`}</span>
              <IconButton icon={X} label="Cancel" onClick={() => { setEditing(null); setReplyTo(null); setDraft(''); }} />
            </div>
          )}
          {!editing && <PendingFiles files={pending} onRemove={(id) => setPending((list) => list.filter((f) => f.id !== id))} />}
          <textarea aria-label={`Message ${channel.name}`} placeholder={`Message ${channel.type === 'text' ? '#' : ''}${channel.name}`} rows={2} value={draft} onChange={(e) => onDraft(e.target.value)} onKeyDown={onKey} style={{ width: '100%', resize: 'none', border: 0, background: 'transparent', outline: 'none', padding: '8px 10px 2px' }} />
          <div style={{ display: 'flex', alignItems: 'center', gap: 2, padding: '2px 4px 4px' }}>
            <IconButton icon={Bold} label="Bold" onClick={() => wrap('**')} />
            <IconButton icon={Italic} label="Italic" onClick={() => wrap('_')} />
            <IconButton icon={Code} label="Inline code" onClick={() => wrap('`')} />
            {canAttach && !editing && <>
              <IconButton icon={Paperclip} label="Attach files" onClick={() => filePicker.current?.click()} />
              <input ref={filePicker} type="file" multiple hidden aria-label="Choose files to attach" onChange={(e) => { const chosen = [...(e.target.files ?? [])]; e.target.value = ''; void attach(chosen); }} />
            </>}
            {canEmote && <EmotePicker communityId={channel.communityId} onPick={(text) => onDraft(`${draft}${draft && !draft.endsWith(' ') ? ' ' : ''}${text} `)} />}
            <IconButton icon={Search} label="Search messages" onClick={() => setQ(q === null ? '' : null)} />
            <span style={{ flex: 1, fontSize: 10.5, color: 'var(--mu-text-3)', paddingLeft: 6 }}>{draft ? 'Draft saved · Shift+Enter for a new line' : 'Markdown and BBCode supported'}</span>
            {charCount(draft.trim()) >= COUNT_FROM && <span className={tooLong ? 'mu-error-text mu-mono' : 'mu-mono'} aria-live="polite" title={`At most ${MAX_BODY} characters`} style={{ fontSize: 10.5, color: tooLong ? undefined : 'var(--mu-text-3)', padding: '0 6px' }}>{charCount(draft.trim())}/{MAX_BODY}</span>}
            <Button variant="primary" disabled={uploading > 0 || tooLong || (!draft.trim() && !(pending.length && !editing))} onClick={() => void submit()}>{uploading ? 'Uploading…' : 'Send'}</Button>
          </div>
        </div>
      </div>
    </div>
  );
}
