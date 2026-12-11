import { useMemo, useState, type KeyboardEvent } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Bold, Code, Forward, Italic, Paperclip, Pencil, Pin, Reply, Search, SmilePlus, Trash2, X } from 'lucide-react';
import type { Channel, Message } from '@/types/models';
import { services } from '@/services/container';
import { qk, useMeFor, useMessages, useUsers } from '@/hooks/queries';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { mentionsMe, renderMessage } from './markup';
import { useDraft } from './useDraft';

const EMOTES = new Set(['o7', 'gg', 'pog', 'hullc', 'salute']);
const focusSearch = (input: HTMLInputElement | null) => { input?.focus(); };
const time = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

/** Text channels, DMs and group DMs. One implementation, any number of panel instances. */
export function ChatView({ channel }: { channel: Channel }) {
  const query = useMessages(channel.id);
  const me = useMeFor(channel.id).data;
  const authorIds = useMemo(() => [...new Set(query.data?.items.flatMap((m) => (m.authorId ? [m.authorId] : [])) ?? [])], [query.data]);
  const users = useUsers(authorIds).data ?? [];
  const nameOf = (id: string | null) => (id ? users.find((u) => u.id === id)?.displayName ?? id : 'Deleted account');
  const compact = useSettings((s) => s.compactConversations);
  const toast = useUi((s) => s.toast);
  const qc = useQueryClient();
  const [draft, setDraft] = useDraft(channel.id);
  const [replyTo, setReplyTo] = useState<Message | null>(null);
  const [editing, setEditing] = useState<Message | null>(null);
  const [q, setQ] = useState<string | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: qk.messages(channel.id) });

  const submit = async () => {
    const body = draft.trim();
    if (!body) return;
    try {
      if (editing) await services().messaging.edit(editing.id, body);
      else await services().messaging.send(channel.id, body, { replyToId: replyTo?.id, markup: /\[\/?\w+\]/.test(body) ? 'bbcode' : 'markdown' });
      setDraft(''); setReplyTo(null); setEditing(null); refresh();
    } catch (e) { toast((e as Error).message); }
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
      <div className="mu-panel-scroll" style={{ display: 'flex', flexDirection: 'column-reverse' }} role="log" aria-live="polite" aria-label={`Messages in ${channel.name}`}>
        <QueryState query={query} isEmpty={(d) => d.items.length === 0} empty={{ title: 'No messages yet', body: `Start the conversation in ${channel.type === 'text' ? '#' : ''}${channel.name}.` }}>
          {(data) => (
            <div style={{ padding: '8px 0' }}>
              {data.items.filter((m) => !q || m.body.toLowerCase().includes(q.toLowerCase())).map((m, i, arr) => {
                const prev = arr[i - 1];
                const head = !compact && (!prev || prev.authorId !== m.authorId || !!m.replyToId);
                const reply = m.replyToId ? data.items.find((x) => x.id === m.replyToId) : undefined;
                const mention = me ? mentionsMe(m.body, me.handle) : false;
                return (
                  <article key={m.id} className="mu-msg" data-mention={mention} style={{ padding: `${head ? 8 : 1}px 14px 2px`, display: 'flex', gap: 10, background: mention ? 'var(--mu-mention)' : undefined, position: 'relative' }}>
                    {!compact && <div style={{ width: 32, flex: 'none' }}>{head && <Avatar name={nameOf(m.authorId)} size={32} />}</div>}
                    <div style={{ flex: 1, minWidth: 0 }}>
                      {reply && <div style={{ fontSize: 11.5, color: 'var(--mu-text-3)' }}><Forward size={12} aria-hidden /> <b>{nameOf(reply.authorId)}</b> {reply.body.slice(0, 80)}</div>}
                      {head && <div style={{ display: 'flex', gap: 7, alignItems: 'baseline' }}><b style={{ fontWeight: 600 }}>{nameOf(m.authorId)}</b><time className="mu-mono" style={{ fontSize: 11, color: 'var(--mu-text-3)' }} dateTime={m.createdAt}>{time(m.createdAt)}</time>{m.pinned && <Pin size={12} aria-label="Pinned" />}</div>}
                      <div style={{ fontSize: compact ? 13 : 13.5, overflowWrap: 'anywhere' }}>
                        {compact && <><time className="mu-mono" style={{ fontSize: 11, color: 'var(--mu-text-3)', marginRight: 6 }}>{time(m.createdAt)}</time><b style={{ marginRight: 6 }}>{nameOf(m.authorId)}</b></>}
                        <span dangerouslySetInnerHTML={{ __html: renderMessage(m.body, m.markup, { meHandle: me?.handle ?? '', emotes: EMOTES }) }} />
                        {m.editedAt && <span style={{ fontSize: 10.5, color: 'var(--mu-text-3)' }}> (edited)</span>}
                      </div>
                      {m.reactions.length > 0 && (
                        <div style={{ display: 'flex', gap: 4, marginTop: 4 }}>
                          {m.reactions.map((r) => <button key={r.emoji} type="button" className="mu-chip" aria-pressed={r.byMe} onClick={() => services().messaging.setReaction(m.id, r.emoji, !r.byMe).then(refresh)}>{r.emoji} {r.count}</button>)}
                        </div>
                      )}
                      {m.threadReplyCount > 0 && <button type="button" className="mu-btn" data-variant="ghost" style={{ color: 'var(--mu-accent)', padding: 0 }}>{m.threadReplyCount} replies</button>}
                    </div>
                    <div className="mu-msg-tools" role="toolbar" aria-label="Message actions">
                      <IconButton icon={SmilePlus} label="React" onClick={() => services().messaging.setReaction(m.id, '👍', !m.reactions.find((r) => r.emoji === '👍')?.byMe).then(refresh)} />
                      <IconButton icon={Reply} label="Reply" onClick={() => setReplyTo(m)} />
                      <IconButton icon={Pin} label={m.pinned ? 'Unpin' : 'Pin'} onClick={() => services().messaging.setPinned(m.id, !m.pinned).then(refresh)} />
                      {m.authorId === me?.id && <IconButton icon={Pencil} label="Edit" onClick={() => { setEditing(m); setDraft(m.body); }} />}
                      {m.authorId === me?.id && <IconButton icon={Trash2} label="Delete" onClick={() => { if (window.confirm('Delete this message for everyone?')) void services().messaging.remove(m.id).then(refresh); }} />}
                    </div>
                  </article>
                );
              })}
            </div>
          )}
        </QueryState>
      </div>
      <div style={{ padding: '0 10px 10px' }}>
        <div style={{ border: '1px solid var(--mu-line-2)', borderRadius: 5, background: 'var(--mu-bg-0)' }}>
          {(replyTo || editing) && (
            <div style={{ display: 'flex', gap: 6, alignItems: 'center', padding: '5px 8px', borderBottom: '1px solid var(--mu-line)', fontSize: 12, color: 'var(--mu-text-2)' }}>
              <span style={{ flex: 1 }}>{editing ? 'Editing message · Esc to cancel' : `Replying to ${nameOf(replyTo!.authorId)}`}</span>
              <IconButton icon={X} label="Cancel" onClick={() => { setEditing(null); setReplyTo(null); setDraft(''); }} />
            </div>
          )}
          <textarea aria-label={`Message ${channel.name}`} placeholder={`Message ${channel.type === 'text' ? '#' : ''}${channel.name}`} rows={2} value={draft} onChange={(e) => setDraft(e.target.value)} onKeyDown={onKey} style={{ width: '100%', resize: 'none', border: 0, background: 'transparent', outline: 'none', padding: '8px 10px 2px' }} />
          <div style={{ display: 'flex', alignItems: 'center', gap: 2, padding: '2px 4px 4px' }}>
            <IconButton icon={Bold} label="Bold" onClick={() => wrap('**')} />
            <IconButton icon={Italic} label="Italic" onClick={() => wrap('_')} />
            <IconButton icon={Code} label="Inline code" onClick={() => wrap('`')} />
            <IconButton icon={Paperclip} label="Attach file" onClick={() => toast('File upload goes through the attachment service (not mocked yet).')} />
            <IconButton icon={Search} label="Search messages" onClick={() => setQ(q === null ? '' : null)} />
            <span style={{ flex: 1, fontSize: 10.5, color: 'var(--mu-text-3)', paddingLeft: 6 }}>{draft ? 'Draft saved · Shift+Enter for a new line' : 'Markdown and BBCode supported'}</span>
            <Button variant="primary" disabled={!draft.trim()} onClick={() => void submit()}>Send</Button>
          </div>
        </div>
      </div>
    </div>
  );
}
