import { useState, type JSX } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, FileText, Folder } from 'lucide-react';
import type { DocumentNode } from '@/types/models';
import { services } from '@/services/container';
import { qk, useMeFor } from '@/hooks/queries';
import { problemOf } from '@/lib/problem';
import { useUi } from '@/stores/uiStore';
import { Button, IconButton, Row } from '@/components/ui/primitives';
import { reorderPositions } from '@/lib/reorder';
import { draftKey, useDocumentDrafts } from '@/stores/documentDraftStore';
import { selectDoc, titleProblem } from './documents';

/** Pages below `id`, at any depth. */
const below = (nodes: DocumentNode[], id: string): Set<string> => {
  const out = new Set<string>();
  for (let grew = true; grew;) { grew = false; for (const n of nodes) if (n.parentId && (n.parentId === id || out.has(n.parentId)) && !out.has(n.id)) { out.add(n.id); grew = true; } }
  return out;
};

/** Pages to pick from, by title: the tree's order is per level, so the flat list in it would be a jumble. */
const byTitle = (nodes: DocumentNode[]) => [...nodes].sort((a, b) => a.title.localeCompare(b.title, undefined, { sensitivity: 'base' }));

/** Reorder (nestable channels; a blog is newest first), rename, move, unpublish and delete one page (editors). Publishing is in the editor, after saving. */
export function PageActions({ node, nodes, channelId, nestable = true }: { node: DocumentNode; nodes: DocumentNode[]; channelId: string; nestable?: boolean }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState<'rename' | 'move' | null>(null);
  const [title, setTitle] = useState(node.title);
  const [parent, setParent] = useState(node.parentId ?? '');
  const [problem, setProblem] = useState<string | null>(null);
  const excluded = below(nodes, node.id).add(node.id);
  const refresh = async () => { await qc.invalidateQueries({ queryKey: qk.docTree(channelId) }); await qc.invalidateQueries({ queryKey: qk.posts(channelId) }); await qc.invalidateQueries({ queryKey: qk.doc(node.id) }); };
  const run = async (work: () => Promise<unknown>) => { try { await work(); setProblem(null); setOpen(null); } catch (e) { setProblem(problemOf(e)); } await refresh(); };
  const rename = () => { const p = titleProblem(title); if (p) { setProblem(p); return; } void run(() => services().documents.updateDocument(node.id, { title: title.trim() })); };
  // Editors see every page, so its siblings are the pages with the same parent, in the server's order.
  const siblings = nodes.filter((n) => n.parentId === node.parentId);
  const at = siblings.findIndex((n) => n.id === node.id);
  const [moving, setMoving] = useState(false);
  const reorder = (to: number) => {
    const changed = reorderPositions(siblings.map((n) => n.id), at, to).filter((e) => siblings.find((n) => n.id === e.id)?.position !== e.position);
    setMoving(true);
    // Disabled until the tree is refetched, so the next move starts from the new order.
    void run(async () => { for (const e of changed) await services().documents.updateDocument(e.id, { position: e.position }); }).finally(() => setMoving(false));
  };
  const remove = () => {
    if (!window.confirm(`Delete “${node.title}” and the pages below it? This cannot be undone.`)) return;
    void run(async () => {
      await services().documents.deleteDocument(node.id);
      // Their unsaved drafts can never be saved or discarded now; keeping them would warn on every close.
      for (const id of [node.id, ...below(nodes, node.id)]) useDocumentDrafts.getState().dropDoc(id);
      useUi.getState().set({ selectedDocument: null });
    });
  };
  return (
    <div style={{ display: 'grid', gap: 6, padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }}>
      <div style={{ display: 'flex', gap: 6, alignItems: 'center', flexWrap: 'wrap' }}>
        <strong style={{ flex: 1, minWidth: 0 }}>{node.title}</strong>
        {nestable && at > 0 && <IconButton icon={ArrowUp} label={`Move ${node.title} up`} disabled={moving} onClick={() => reorder(at - 1)} />}
        {nestable && at >= 0 && at < siblings.length - 1 && <IconButton icon={ArrowDown} label={`Move ${node.title} down`} disabled={moving} onClick={() => reorder(at + 1)} />}
        <Button variant="ghost" onClick={() => { setTitle(node.title); setOpen(open === 'rename' ? null : 'rename'); }}>Rename</Button>
        {nestable && <Button variant="ghost" onClick={() => { setParent(node.parentId ?? ''); setOpen(open === 'move' ? null : 'move'); }}>Move</Button>}
        {node.status === 'published' && <Button variant="ghost" onClick={() => void run(() => services().documents.updateDocument(node.id, { status: 'draft' }))}>Unpublish</Button>}
        <Button variant="danger" onClick={remove}>Delete</Button>
      </div>
      {open === 'rename' && <div style={{ display: 'flex', gap: 6 }}><input className="mu-input" style={{ flex: 1 }} aria-label="New title" value={title} onChange={(e) => setTitle(e.target.value)} /><Button variant="primary" onClick={rename}>Save title</Button></div>}
      {open === 'move' && (
        <div style={{ display: 'flex', gap: 6 }}>
          <select className="mu-input" style={{ flex: 1 }} aria-label="Move under" value={parent} onChange={(e) => setParent(e.target.value)}>
            <option value="">Top level</option>
            {byTitle(nodes.filter((n) => !excluded.has(n.id))).map((n) => <option key={n.id} value={n.id}>{n.title}</option>)}
          </select>
          <Button variant="primary" onClick={() => void run(() => services().documents.updateDocument(node.id, { parentId: parent || null }))}>Move page</Button>
        </div>
      )}
      {problem && <p role="alert" className="mu-error-text" style={{ fontSize: 12 }}>{problem}</p>}
    </div>
  );
}

export function NewPage({ nodes, channelId, onDone }: { nodes: DocumentNode[]; channelId: string; onDone: () => void }) {
  const qc = useQueryClient();
  const [title, setTitle] = useState('');
  const [parent, setParent] = useState(useUi.getState().selectedDocument?.id ?? '');
  const [problem, setProblem] = useState<string | null>(null);
  const create = async () => {
    const p = titleProblem(title);
    if (p) { setProblem(p); return; }
    try {
      const made = await services().documents.createDocument(channelId, parent && nodes.some((n) => n.id === parent) ? { title: title.trim(), parentId: parent } : { title: title.trim() });
      await qc.invalidateQueries({ queryKey: qk.docTree(channelId) });
      selectDoc(made.id, channelId);
      onDone();
    } catch (e) { setProblem(problemOf(e)); }
  };
  return (
    <div style={{ display: 'grid', gap: 6, padding: 8, borderBottom: '1px solid var(--mu-line)', fontSize: 12 }}>
      <label style={{ display: 'grid', gap: 3 }}>Title<input className="mu-input" value={title} onChange={(e) => setTitle(e.target.value)} /></label>
      <label style={{ display: 'grid', gap: 3 }}>Under<select className="mu-input" value={nodes.some((n) => n.id === parent) ? parent : ''} onChange={(e) => setParent(e.target.value)}><option value="">Top level</option>{byTitle(nodes).map((n) => <option key={n.id} value={n.id}>{n.title}</option>)}</select></label>
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <div style={{ display: 'flex', gap: 6 }}><Button variant="primary" onClick={() => void create()}>Create page</Button><Button variant="ghost" onClick={onDone}>Cancel</Button></div>
    </div>
  );
}

export function Tree({ nodes, current, channelId }: { nodes: DocumentNode[]; current: string; channelId: string }) {
  const drafts = useDocumentDrafts((s) => s.drafts);
  const me = useMeFor(channelId).data?.id;
  const known = new Set(nodes.map((n) => n.id));
  // A page whose parent I can't see (a draft, for readers) shows at the top level.
  const parentOf = (n: DocumentNode) => (n.parentId && known.has(n.parentId) ? n.parentId : null);
  const render = (parent: string | null, depth: number): JSX.Element[] => nodes.filter((n) => parentOf(n) === parent).flatMap((n) => [
    <div key={n.id} data-depth={depth}>
      <Row indent={depth * 14} selected={n.id === current} onClick={() => selectDoc(n.id, channelId)} leading={nodes.some((c) => parentOf(c) === n.id) ? <Folder size={15} aria-hidden /> : <FileText size={15} aria-hidden />}
        title={n.title} trailing={me && drafts[draftKey(me, n.id)] ? <span className="mu-tag" style={{ color: 'var(--mu-warn)' }}>Unsaved</span> : n.status === 'draft' ? <span className="mu-tag">Draft</span> : null} />
    </div>,
    ...render(n.id, depth + 1),
  ]);
  return <nav aria-label="Documents">{render(null, 0)}</nav>;
}
