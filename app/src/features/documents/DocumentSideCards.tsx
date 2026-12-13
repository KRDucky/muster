import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import DOMPurify from 'dompurify';
import { services } from '@/services/container';
import { qk, useDocComments, useDocContent, useDocTree, useMeFor, useRevision, useRevisions, useUsers } from '@/hooks/queries';
import { problemOf } from '@/lib/problem';
import { Avatar, Button, Row, Section } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { docLinkTarget, md, selectDoc } from './documents';

/** The side cards beside a page: contents, revisions, comments and related pages. */
export function DocumentOutline({ docId }: { docId: string }) {
  const query = useDocContent(docId);
  return <div className="mu-panel mu-panel-scroll"><QueryState query={query}>{(c) => { const hs = [...c.markdown.matchAll(/^(#{1,3}) (.+)$/gm)]; return hs.length ? <nav aria-label="Table of contents">{hs.map((h, i) => <Row key={i} indent={(h[1]!.length - 1) * 14} title={h[2]} />)}</nav> : <StateMessage title="No headings" body="Add headings to build a table of contents." />; }}</QueryState></div>;
}

export function DocumentHistory({ docId, canEdit }: { docId: string; canEdit: boolean }) {
  const query = useRevisions(docId);
  const authors = useUsers(query.data?.flatMap((r) => (r.authorId ? [r.authorId] : [])) ?? []).data ?? [];
  const [viewing, setViewing] = useState<number | null>(null);
  const shown = useRevision(docId, viewing);
  const [problem, setProblem] = useState<string | null>(null);
  const qc = useQueryClient();
  const restore = async (revision: number) => {
    if (!window.confirm(`Restore revision ${revision}? It is saved as a new revision; nothing is lost.`)) return;
    try { await services().documents.restoreRevision(docId, revision); setProblem(null); setViewing(null); } catch (e) { setProblem(problemOf(e)); }
    await qc.invalidateQueries({ queryKey: qk.doc(docId) });
    await qc.invalidateQueries({ queryKey: qk.revisions(docId) });
  };
  if (viewing !== null) {
    return (
      <div className="mu-panel-scroll" style={{ padding: '10px 22px' }}>
        <div style={{ display: 'flex', gap: 6, alignItems: 'center', marginBottom: 8 }}><Button variant="ghost" onClick={() => setViewing(null)}>Back to history</Button><strong>Revision {viewing}</strong></div>
        <QueryState query={shown}>{(r) => <article className="mu-prose" style={{ maxWidth: 760 }} dangerouslySetInnerHTML={{ __html: DOMPurify.sanitize(md.render(r.markdown)) }} />}</QueryState>
      </div>
    );
  }
  return (
    <div className="mu-panel-scroll">
      {problem && <p role="alert" className="mu-error-text" style={{ margin: 8 }}>{problem}</p>}
      <QueryState query={query}>{(revs) => (
        <ul aria-label="Revisions" style={{ listStyle: 'none', margin: 0, padding: 0 }}>
          {revs.map((r, i) => (
            <li key={r.revision}><Row title={`Revision ${r.revision}${i === 0 ? ' · current' : ''}`}
              sub={[r.authorId ? authors.find((a) => a.id === r.authorId)?.displayName ?? '…' : 'Deleted account', new Date(r.createdAt).toLocaleString(), r.note].filter(Boolean).join(' · ')}
              trailing={<span style={{ display: 'flex', gap: 4 }}>
                <Button variant="ghost" aria-label={`View revision ${r.revision}`} onClick={() => setViewing(r.revision)}>View</Button>
                {canEdit && i > 0 && <Button aria-label={`Restore revision ${r.revision}`} onClick={() => void restore(r.revision)}>Restore</Button>}
              </span>} /></li>
          ))}
        </ul>
      )}</QueryState>
    </div>
  );
}

const bodyProblem = (body: string) => (!body.trim() ? 'Write something first' : [...body.trim()].length > 2000 ? 'At most 2000 characters' : null);

/** Comments on a page, oldest first. Authors edit and delete theirs; editors delete any. */
export function DocumentComments({ docId, canEdit, anchor, onAnchor }: { docId: string; canEdit: boolean; anchor: string; onAnchor: (a: string) => void }) {
  const query = useDocComments(docId);
  const me = useMeFor(docId).data;
  const authors = useUsers(query.data?.flatMap((c) => (c.authorId ? [c.authorId] : [])) ?? []).data ?? [];
  const qc = useQueryClient();
  const [text, setText] = useState('');
  const [editing, setEditing] = useState<{ id: string; body: string } | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const run = async (work: () => Promise<unknown>) => {
    try { await work(); setProblem(null); return true; } catch (e) { setProblem(problemOf(e)); return false; } finally { await qc.invalidateQueries({ queryKey: qk.comments(docId) }); }
  };
  const add = async () => {
    const p = bodyProblem(text);
    if (p) { setProblem(p); return; }
    if (await run(() => services().documents.addComment(docId, anchor, text.trim()))) { setText(''); onAnchor(''); }
  };
  const saveEdit = async () => {
    if (!editing) return;
    const p = bodyProblem(editing.body);
    if (p) { setProblem(p); return; }
    if (await run(() => services().documents.editComment(editing.id, editing.body.trim()))) setEditing(null);
  };
  return (
    <div className="mu-panel">
      <div className="mu-panel-scroll" style={{ padding: 8, display: 'grid', gap: 8, alignContent: 'start' }}>
        <QueryState query={query} isEmpty={(c) => !c.length} empty={{ title: 'No comments', body: 'Start a discussion on this page.' }}>{(cs) => <>{cs.map((c) => {
          const name = c.authorId ? authors.find((a) => a.id === c.authorId)?.displayName ?? '…' : 'Deleted account';
          const mine = !!me && c.authorId === me.id;
          return (
            <article key={c.id} aria-label={`Comment by ${name}`} style={{ display: 'grid', gap: 4, padding: 8, border: '1px solid var(--mu-line)', borderRadius: 6 }}>
              <div style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}><Avatar name={name} /><strong>{name}</strong><span style={{ color: 'var(--mu-text-3)' }}>{new Date(c.createdAt).toLocaleString()}</span></div>
              {c.anchor && <blockquote style={{ margin: 0, paddingLeft: 8, borderLeft: '2px solid var(--mu-line)', color: 'var(--mu-text-2)', fontSize: 12 }}>{c.anchor}</blockquote>}
              {editing?.id === c.id
                ? <div style={{ display: 'flex', gap: 6 }}><textarea className="mu-input" style={{ flex: 1 }} aria-label="Edit comment" value={editing.body} onChange={(e) => setEditing({ id: c.id, body: e.target.value })} /><Button variant="primary" onClick={() => void saveEdit()}>Save</Button><Button variant="ghost" onClick={() => setEditing(null)}>Cancel</Button></div>
                : <p style={{ margin: 0, whiteSpace: 'pre-wrap' }}>{c.body}</p>}
              {(mine || canEdit) && editing?.id !== c.id && (
                <div style={{ display: 'flex', gap: 4 }}>
                  {mine && <Button variant="ghost" onClick={() => setEditing({ id: c.id, body: c.body })}>Edit</Button>}
                  <Button variant="ghost" onClick={() => { if (window.confirm('Delete this comment?')) void run(() => services().documents.deleteComment(c.id)); }}>Delete</Button>
                </div>
              )}
            </article>
          );
        })}</>}</QueryState>
      </div>
      <div style={{ display: 'grid', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)' }}>
        {anchor && <div style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}><span style={{ flex: 1, color: 'var(--mu-text-2)' }}>On “{anchor}”</span><Button variant="ghost" onClick={() => onAnchor('')}>Remove quote</Button></div>}
        {problem && <p role="alert" className="mu-error-text" style={{ fontSize: 12 }}>{problem}</p>}
        <div style={{ display: 'flex', gap: 6 }}><textarea className="mu-input" style={{ flex: 1 }} rows={2} aria-label="Add a comment" placeholder="Add a comment" value={text} onChange={(e) => setText(e.target.value)} /><Button variant="primary" onClick={() => void add()}>Comment</Button></div>
      </div>
    </div>
  );
}

export function DocumentRelated({ docId, channelId }: { docId: string; channelId: string | undefined }) {
  const content = useDocContent(docId);
  const tree = useDocTree(channelId).data ?? [];
  return <div className="mu-panel mu-panel-scroll"><QueryState query={content}>{(c) => { const links = [...new Set([...c.markdown.matchAll(/\]\(doc:([\w-]+)\)/g)].map((m) => docLinkTarget(m[1]!, docId)))]; return <Section label="Links from this page">{links.length ? links.map((id) => <Row key={id} title={tree.find((n) => n.id === id)?.title ?? `Missing page: ${id.split('|').pop()}`} onClick={() => selectDoc(id)} />) : <Row title="No internal links" />}</Section>; }}</QueryState></div>;
}
