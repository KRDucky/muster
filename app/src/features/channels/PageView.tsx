import { useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import MarkdownIt from 'markdown-it';
import { sanitize } from '@/lib/sanitize';
import { Check } from 'lucide-react';
import type { Channel } from '@/types/models';
import { services } from '@/services/container';
import { qk, useChannelPage, useMeFor, useMyPermissions, useUsers } from '@/hooks/queries';
import { can } from '@/lib/permissions';
import { problemOf } from '@/lib/problem';
import { ApiError } from '@/services/http/client';
import { Button, Row, Section } from '@/components/ui/primitives';
import { draftKey, useDocumentDrafts } from '@/stores/documentDraftStore';
import { OldDraftNotice } from '@/features/documents/OldDraftNotice';
import { QueryState, StateMessage } from '@/components/ui/QueryState';

const md = new MarkdownIt({ html: false, linkify: true });
const LIMIT = 100_000;

/** A welcome or rules channel's page. Members accept the rules they read; managers edit the page. */
export function PageView({ channel }: { channel: Channel }) {
  // Keyed by channel: nothing on screen (an edit above all) carries into another channel.
  return <ChannelPage key={channel.id} channel={channel} />;
}

function ChannelPage({ channel }: { channel: Channel }) {
  const query = useChannelPage(channel.id);
  const canManage = can(useMyPermissions(channel.communityId).data, 'channels.manage');
  const qc = useQueryClient();
  // An unsaved edit lives in the persisted draft store, like a document's: a reload or closed panel keeps it.
  // Mine only: another account's owned edit on this device is never shown or saved. None until I am known.
  const me = useMeFor(channel.id).data?.id;
  const key = me ? draftKey(me, `page:${channel.id}`) : null;
  const draft = useDocumentDrafts((st) => (key ? st.drafts[key] : undefined));
  // An edit from before drafts had owners (keyed by the page alone): offered while I have none of my own.
  const oldKey = `page:${channel.id}`;
  const oldDraft = useDocumentDrafts((st) => (key && !draft ? st.drafts[oldKey] : undefined));
  /** The old edit becomes mine on the revision it was written against: a page changed since then is a conflict on save. */
  const openOldDraft = () => {
    if (!oldDraft || !key) return;
    useDocumentDrafts.getState().setDraft(key, oldDraft.markdown, oldDraft.baseRevision, oldDraft.base);
    useDocumentDrafts.getState().clearDraft(oldKey);
    setOpen(true);
  };
  // Open without a draft until the text differs from the page: opening the editor alone leaves nothing unsaved.
  const [open, setOpen] = useState(false);
  // No editor while I am not known: what I typed could not be kept. My draft comes back with me.
  const editing = !key ? null : draft ? { text: draft.markdown, base: draft.baseRevision } : open && query.data ? { text: query.data.markdown, base: query.data.revision } : null;
  /** `baseText`: the text of revision `base` when it is not the page loaded here (a conflict's newer revision). */
  const setEditing = (e: { text: string; base: number; baseText?: string } | null) => {
    const { setDraft, clearDraft } = useDocumentDrafts.getState();
    setOpen(!!e);
    if (!key) return;
    if (e && !(e.text === query.data?.markdown && e.base === query.data.revision)) setDraft(key, e.text, e.base, e.baseText ?? (e.base === query.data?.revision ? query.data.markdown : undefined));
    else clearDraft(key);
  };
  const [theirs, setTheirs] = useState<string | null>(null);
  const [showTheirs, setShowTheirs] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: qk.page(channel.id) });
  const save = async () => {
    if (!editing) return;
    if (editing.text.length > LIMIT) { setProblem('Too long: at most 100 000 characters'); return; }
    try {
      await services().pages.savePage(channel.id, editing.text, editing.base);
      setEditing(null); setProblem(null); setTheirs(null); setShowTheirs(false);
    } catch (e) {
      if (e instanceof ApiError && e.code === 'revision_conflict') {
        // Their change is on the server now: saving again replaces it knowingly, Cancel shows it.
        const latest = await services().pages.getPage(channel.id).catch(() => null);
        setEditing(latest ? { text: editing.text, base: latest.revision, baseText: latest.markdown } : editing);
        setTheirs(latest?.markdown ?? null);
        setProblem('Someone changed this page; your text is kept. Compare with their version, then save again to replace it.');
      } else setProblem(problemOf(e));
    }
    await refresh();
  };
  const accept = async (revision: number) => {
    try { await services().pages.acceptRules(channel.id, revision); setProblem(null); } catch (e) { setProblem(problemOf(e)); }
    await refresh();
  };
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: '18px 22px' }}>
      <QueryState query={query}>
        {(page) => (
          <div style={{ maxWidth: 760, display: 'grid', gap: 12 }}>
            {problem && <p role="alert" className="mu-error-text">{problem}</p>}
            {oldDraft && canManage && <OldDraftNotice onOpen={openOldDraft} onDiscard={() => useDocumentDrafts.getState().clearDraft(oldKey)} />}
            {editing ? (
              <>
                <textarea className="mu-input mu-mono" aria-label="Page text" spellCheck rows={18} value={editing.text} onChange={(e) => setEditing({ ...editing, text: e.target.value })} />
                <div style={{ display: 'flex', gap: 6 }}>
                  <Button variant="primary" onClick={() => void save()}>Save page</Button>
                  {theirs !== null && <Button variant="ghost" aria-expanded={showTheirs} onClick={() => setShowTheirs(!showTheirs)}>{showTheirs ? 'Hide their version' : 'Show their version'}</Button>}
                  <Button variant="ghost" onClick={() => {
                    if (editing.text !== page.markdown && !window.confirm('Discard your changes to this page?')) return;
                    setEditing(null); setProblem(null); setTheirs(null); setShowTheirs(false);
                  }}>Cancel</Button>
                </div>
                {showTheirs && theirs !== null && <section aria-label="Their version" style={{ border: '1px solid var(--mu-line)', borderRadius: 6, padding: 10 }}><article className="mu-prose" dangerouslySetInnerHTML={{ __html: sanitize(md.render(theirs)) }} /></section>}
              </>
            ) : (
              <>
                {canManage && key && <div><Button onClick={() => setEditing({ text: page.markdown, base: page.revision })}>{page.revision ? 'Edit page' : 'Write page'}</Button></div>}
                {page.revision === 0 || !page.markdown ? <StateMessage title="Nothing here yet" body={canManage ? 'Write this page with Write page.' : 'Moderators have not written this page yet.'} />
                  : <article className="mu-prose" dangerouslySetInnerHTML={{ __html: sanitize(md.render(page.markdown)) }} />}
              </>
            )}
            {channel.type === 'rules' && page.revision > 0 && !editing && (
              page.acceptedRevision === page.revision
                ? <p role="status" style={{ margin: 0, display: 'flex', gap: 6, alignItems: 'center', color: 'var(--mu-ok)' }}><Check size={16} aria-hidden /> You accepted these rules.</p>
                : <div style={{ display: 'grid', gap: 6, justifyItems: 'start' }}>
                    {page.acceptedRevision != null && <p style={{ margin: 0, color: 'var(--mu-warn)' }}>The rules changed since you accepted them.</p>}
                    <Button variant="primary" onClick={() => void accept(page.revision)}>I have read and accept the rules</Button>
                  </div>
            )}
            {channel.type === 'rules' && canManage && page.revision > 0 && <Acceptances channelId={channel.id} current={page.revision} />}
          </div>
        )}
      </QueryState>
    </div>
  );
}

function Acceptances({ channelId, current }: { channelId: string; current: number }) {
  const query = useQuery({ queryKey: [...qk.page(channelId), 'acceptances'], queryFn: () => services().pages.listAcceptances(channelId), refetchInterval: 60_000 });
  const users = useUsers(query.data?.map((a) => a.userId) ?? []).data ?? [];
  return (
    <Section label="Who accepted">
      <QueryState query={query} isEmpty={(l) => !l.length} empty={{ title: 'Nobody yet', body: 'Members who accept the rules show here.' }}>
        {(list) => (
          <ul aria-label="Who accepted" style={{ listStyle: 'none', margin: 0, padding: 0 }}>
            {list.map((a) => <li key={a.userId}><Row title={users.find((u) => u.id === a.userId)?.displayName ?? '…'} sub={`revision ${a.revision} · ${a.revision === current ? 'current' : 'before the latest'} · ${new Date(a.acceptedAt).toLocaleString()}`} /></li>)}
          </ul>
        )}
      </QueryState>
    </Section>
  );
}
