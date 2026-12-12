import { useEffect, useMemo, useRef, useState, type JSX } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { EditorContent, useEditor, type Editor } from '@tiptap/react';
import MarkdownIt from 'markdown-it';
import DOMPurify from 'dompurify';
import bbobHTML from '@bbob/html';
import presetHTML5 from '@bbob/preset-html5';
import type { IDockviewPanelProps } from 'dockview-react';
import { Bold, Code2, FileText, Folder, Heading1, Heading2, ImagePlus, Italic, Link2, List, Quote, Table2, Video as YoutubeIcon } from 'lucide-react';
import type { DocumentNode } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { services } from '@/services/container';
import { qk, useDocComments, useDocContent, useDocTree, useRevisions, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { resolveDocumentSource, useDocumentDrafts } from '@/stores/documentDraftStore';
import { documentExtensions } from './editorExtensions';

const md = new MarkdownIt({ html: false, linkify: true });
type Mode = 'rich' | 'markdown' | 'split';

const useSelectedDoc = () => useUi((s) => s.selectedDocumentId);
const selectDoc = (id: string) => useUi.getState().set({ selectedDocumentId: id });

/**
 * Rich text (Tiptap) ⇄ Markdown source ⇄ split live preview. BBCode can be imported.
 * Unsaved edits live in the persisted draft store, so switching documents, closing the panel or
 * a server refetch never discards them. A newer server revision raises a conflict instead of overwriting.
 */
export function DocumentEditor({ docId }: { docId: string }) {
  const query = useDocContent(docId);
  const tree = useDocTree().data ?? [];
  const node = tree.find((n) => n.id === docId);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const draft = useDocumentDrafts((s) => s.drafts[docId]);
  const { setDraft, clearDraft } = useDocumentDrafts.getState();
  const [mode, setMode] = useState<Mode>('rich');
  const [source, setSource] = useState('');
  const [saving, setSaving] = useState(false);
  const savePending = useRef(false);
  const baseRevision = useRef<number | null>(null);
  const appliedServerRevision = useRef<number | null>(null);
  const dirty = !!draft;

  const onLocalEdit = (markdown: string) => {
    setSource(markdown);
    if (baseRevision.current !== null) setDraft(docId, markdown, baseRevision.current);
  };

  const editor = useEditor({
    extensions: documentExtensions(),
    content: '',
    onUpdate: ({ editor: ed }) => onLocalEdit(getMd(ed)),
    editorProps: {
      attributes: { class: 'mu-prose', 'aria-label': 'Document editor' },
      handleClickOn: (_v, _p, n) => { const href = n.marks.find((m) => m.type.name === 'link')?.attrs.href as string | undefined; if (href?.startsWith('doc:')) { selectDoc(href.slice(4)); return true; } return false; },
    },
  });

  const resolved = query.data ? resolveDocumentSource(query.data, draft) : null;

  // Apply server content once per server revision. Refetches of the same revision never touch the editor.
  useEffect(() => {
    if (!query.data || !editor || !resolved || appliedServerRevision.current === query.data.revision) return;
    const first = appliedServerRevision.current === null;
    appliedServerRevision.current = query.data.revision;
    if (resolved.kind === 'conflict' && !first) return; // keep what the user is editing; banner asks what to do
    baseRevision.current = resolved.revision;
    editor.commands.setContent(resolved.markdown, { contentType: 'markdown', emitUpdate: false });
    setSource(resolved.markdown);
  }, [query.data, editor, resolved]);

  const save = async (publish = false) => {
    if (!query.data || savePending.current || resolved?.kind === 'conflict') return;
    savePending.current = true;
    setSaving(true);
    const submittedDraft = useDocumentDrafts.getState().drafts[docId];
    try {
      const saved = await services().documents.save(docId, source, baseRevision.current ?? query.data.revision);
      const currentDraft = useDocumentDrafts.getState().drafts[docId];
      baseRevision.current = saved.revision;
      appliedServerRevision.current = saved.revision;
      if (currentDraft === submittedDraft) clearDraft(docId);
      else if (currentDraft) setDraft(docId, currentDraft.markdown, saved.revision);
      qc.setQueryData(qk.doc(docId), saved);
      if (publish) {
        await services().documents.publish(docId);
        await qc.invalidateQueries({ queryKey: qk.docTree() });
        toast('Published in the mock workspace.');
      }
      await qc.invalidateQueries({ queryKey: qk.revisions(docId) });
    } catch (error) {
      await qc.invalidateQueries({ queryKey: qk.doc(docId) });
      toast(error instanceof Error ? error.message : 'The document operation failed.');
    } finally {
      savePending.current = false;
      setSaving(false);
    }
  };
  const keepDraft = () => { if (!query.data) return; baseRevision.current = query.data.revision; setDraft(docId, source, query.data.revision); };
  const discardDraft = () => {
    clearDraft(docId);
    if (query.data && editor) { baseRevision.current = query.data.revision; editor.commands.setContent(query.data.markdown, { contentType: 'markdown', emitUpdate: false }); setSource(query.data.markdown); }
  };
  const importBbcode = () => { const text = window.prompt('Paste BBCode'); if (text && editor) editor.commands.insertContent(DOMPurify.sanitize(bbobHTML(text, presetHTML5()))); };
  const preview = useMemo(() => DOMPurify.sanitize(md.render(source)), [source]);

  if (!editor) return null;
  const tools: [typeof Bold, string, () => void][] = [
    [Heading1, 'Heading 1', () => editor.chain().focus().toggleHeading({ level: 1 }).run()],
    [Heading2, 'Heading 2', () => editor.chain().focus().toggleHeading({ level: 2 }).run()],
    [Bold, 'Bold', () => editor.chain().focus().toggleBold().run()],
    [Italic, 'Italic', () => editor.chain().focus().toggleItalic().run()],
    [List, 'Bullet list', () => editor.chain().focus().toggleBulletList().run()],
    [Quote, 'Quote', () => editor.chain().focus().toggleBlockquote().run()],
    [Code2, 'Code block', () => editor.chain().focus().toggleCodeBlock().run()],
    [Table2, 'Insert table', () => editor.chain().focus().insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run()],
    [ImagePlus, 'Embed image', () => { const src = window.prompt('Image URL'); if (src && URL.canParse(src) && new URL(src).protocol === 'https:') editor.chain().focus().setImage({ src }).run(); }],
    [YoutubeIcon, 'Embed video', () => { const src = window.prompt('Video URL'); if (src) editor.commands.setYoutubeVideo({ src }); }],
    [Link2, 'Link to document', () => { const id = window.prompt('Document id (e.g. comms) or URL'); if (id) editor.chain().focus().setLink({ href: /^https?:/.test(id) ? id : `doc:${id}` }).run(); }],
  ];

  return (
    <QueryState query={query}>
      {() => (
        <div className="mu-panel">
          <div role="toolbar" aria-label="Formatting" style={{ display: 'flex', flexWrap: 'wrap', gap: 2, alignItems: 'center', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }}>
            <Segmented label="Editor mode" value={mode} onChange={(m) => { if (m === 'rich' && mode !== 'rich') editor.commands.setContent(source, { contentType: 'markdown', emitUpdate: false }); setMode(m); }} options={[{ value: 'rich', label: 'Rich text' }, { value: 'markdown', label: 'Markdown' }, { value: 'split', label: 'Split preview' }]} />
            <span style={{ width: 8 }} />
            {mode === 'rich' && tools.map(([Icon, label, run]) => <IconButton key={label} icon={Icon} label={label} onClick={run} />)}
            {mode === 'rich' && <Button variant="ghost" onClick={importBbcode}>Import BBCode</Button>}
            <span style={{ flex: 1 }} />
            <span className="mu-tag" style={{ color: node?.status === 'draft' || dirty ? 'var(--mu-warn)' : 'var(--mu-ok)' }}>{dirty ? 'Unsaved changes' : node?.status === 'draft' ? 'Draft' : 'Published'}</span>
            {dirty && <Button variant="ghost" onClick={() => { if (window.confirm('Discard your unsaved changes to this document?')) discardDraft(); }}>Discard</Button>}
            <Button disabled={!dirty || saving || resolved?.kind === 'conflict'} onClick={() => void save()}>Save</Button>
            <Button variant="primary" disabled={saving || resolved?.kind === 'conflict'} onClick={() => void save(true)}>Publish</Button>
          </div>
          {resolved?.kind === 'conflict' && (
            <div role="alert" style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)', background: 'oklch(0.8 0.12 80 / 0.12)', fontSize: 12 }}>
              <span style={{ flex: 1 }}>Someone saved revision {resolved.serverRevision} while you were editing revision {resolved.revision}. Your changes are kept as a draft.</span>
              <Button onClick={keepDraft}>Keep my draft</Button>
              <Button variant="danger" onClick={() => { if (window.confirm('Discard your draft and load the latest revision?')) discardDraft(); }}>Load latest</Button>
            </div>
          )}
          <div style={{ flex: 1, minHeight: 0, display: 'flex' }}>
            {mode !== 'rich' && <textarea aria-label="Markdown source" spellCheck={false} value={source} onChange={(e) => onLocalEdit(e.target.value)} style={{ flex: 1, minWidth: 0, border: 0, borderRight: '1px solid var(--mu-line)', resize: 'none', outline: 'none', padding: '16px 18px', background: 'var(--mu-bg-0)', fontFamily: 'var(--mu-font-mono)', fontSize: 12.5, lineHeight: 1.65 }} />}
            {mode === 'rich' && <div className="mu-panel-scroll"><EditorContent editor={editor} /></div>}
            {mode === 'split' && <div className="mu-panel-scroll mu-prose" dangerouslySetInnerHTML={{ __html: preview }} />}
          </div>
        </div>
      )}
    </QueryState>
  );
}

const getMd = (ed: Editor): string => ed.getMarkdown();

export function DocumentEditorPanel({ params }: IDockviewPanelProps<ModuleParams>) {
  const selected = useSelectedDoc();
  return <DocumentEditor key={params.documentId ?? selected} docId={params.documentId ?? selected} />;
}

function Tree({ nodes, current, space }: { nodes: DocumentNode[]; current: string; space?: string }) {
  const drafts = useDocumentDrafts((s) => s.drafts);
  const render = (parent: string | null, depth: number): JSX.Element[] => nodes.filter((n) => n.parentId === parent && (!space || n.spaceId === space)).flatMap((n) => [
    <Row key={n.id} indent={depth * 14} selected={n.id === current} onClick={() => selectDoc(n.id)} leading={nodes.some((c) => c.parentId === n.id) ? <Folder size={15} aria-hidden /> : <FileText size={15} aria-hidden />} title={n.title} trailing={drafts[n.id] ? <span className="mu-tag" style={{ color: 'var(--mu-warn)' }}>Unsaved</span> : n.status === 'draft' ? <span className="mu-tag" style={{ color: 'var(--mu-warn)' }}>Draft</span> : null} />,
    ...render(n.id, depth + 1),
  ]);
  return <nav aria-label="Documents">{render(null, 0)}</nav>;
}

export function DocumentTreePanel() {
  const query = useDocTree();
  const current = useSelectedDoc();
  const [q, setQ] = useState('');
  return (
    <div className="mu-panel">
      <div style={{ padding: 8 }}><input className="mu-input" style={{ width: '100%' }} aria-label="Search documents" placeholder="Search documents" value={q} onChange={(e) => setQ(e.target.value)} /></div>
      <div className="mu-panel-scroll"><QueryState query={query}>{(nodes) => <Tree nodes={q ? nodes.filter((n) => n.title.toLowerCase().includes(q.toLowerCase())).map((n) => ({ ...n, parentId: null })) : nodes} current={current} />}</QueryState></div>
    </div>
  );
}

/** Document channel = tree + editor in one panel, scoped to the channel's space. */
export function DocumentChannelView({ spaceId }: { spaceId: string }) {
  const query = useDocTree(spaceId);
  const current = useSelectedDoc();
  return (
    <QueryState query={query} isEmpty={(n) => n.length === 0} empty={{ title: 'No documents yet', body: 'Create the first page from a template.' }}>
      {(nodes) => {
        const docId = nodes.some((n) => n.id === current) ? current : nodes[0]!.id;
        return <div className="mu-panel" style={{ flexDirection: 'row' }}><div style={{ width: 'clamp(160px, 26%, 240px)', borderRight: '1px solid var(--mu-line)', overflow: 'auto' }}><Tree nodes={nodes} current={docId} space={spaceId} /></div><div style={{ flex: 1, minWidth: 0 }}><DocumentEditor key={docId} docId={docId} /></div></div>;
      }}
    </QueryState>
  );
}

export function DocumentOutlinePanel() {
  const query = useDocContent(useSelectedDoc());
  return <div className="mu-panel mu-panel-scroll"><QueryState query={query}>{(c) => { const hs = [...c.markdown.matchAll(/^(#{1,3}) (.+)$/gm)]; return hs.length ? <nav aria-label="Table of contents">{hs.map((h, i) => <Row key={i} indent={(h[1]!.length - 1) * 14} title={h[2]} />)}</nav> : <StateMessage title="No headings" body="Add headings to build a table of contents." />; }}</QueryState></div>;
}

export function DocumentRevisionsPanel() {
  const docId = useSelectedDoc();
  const query = useRevisions(docId);
  const qc = useQueryClient();
  return <div className="mu-panel mu-panel-scroll"><QueryState query={query}>{(revs) => <Section label="Revision history">{revs.map((r, i) => <Row key={r.revision} title={`Revision ${r.revision}${i === 0 ? ' · current' : ''}`} sub={`${r.authorId} · ${new Date(r.createdAt).toLocaleDateString()} · ${r.note}`} trailing={i > 0 ? <Button onClick={async () => { if (window.confirm(`Restore revision ${r.revision}? The current text is kept as a new revision.`)) { await services().documents.restoreRevision(docId, r.revision); await qc.invalidateQueries({ queryKey: qk.doc(docId) }); } }}>Restore</Button> : null} />)}</Section>}</QueryState></div>;
}

export function DocumentCommentsPanel() {
  const docId = useSelectedDoc();
  const query = useDocComments(docId);
  const authors = useUsers(query.data?.flatMap((c) => (c.authorId ? [c.authorId] : [])) ?? []).data ?? [];
  const qc = useQueryClient();
  const [text, setText] = useState('');
  const add = async () => { if (!text.trim()) return; await services().documents.addComment(docId, 'Document', text.trim()); setText(''); await qc.invalidateQueries({ queryKey: qk.comments(docId) }); };
  return (
    <div className="mu-panel">
      <div className="mu-panel-scroll"><QueryState query={query} isEmpty={(c) => !c.length} empty={{ title: 'No comments', body: 'Start a discussion on this document.' }}>{(cs) => <>{cs.map((c) => <Row key={c.id} leading={<Avatar name={authors.find((a) => a.id === c.authorId)?.displayName ?? 'Deleted account'} />} title={c.body} sub={`on “${c.anchor}”`} />)}</>}</QueryState></div>
      <div style={{ display: 'flex', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)' }}><input className="mu-input" style={{ flex: 1 }} aria-label="Add a comment" placeholder="Add a comment" value={text} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && void add()} /><Button variant="primary" onClick={() => void add()}>Comment</Button></div>
    </div>
  );
}

export function DocumentRelatedPanel() {
  const docId = useSelectedDoc();
  const content = useDocContent(docId);
  const tree = useDocTree().data ?? [];
  return <div className="mu-panel mu-panel-scroll"><QueryState query={content}>{(c) => { const links = [...c.markdown.matchAll(/\]\(doc:([\w-]+)\)/g)].map((m) => m[1]!); return <Section label="Links from this page">{links.length ? links.map((id) => <Row key={id} title={tree.find((n) => n.id === id)?.title ?? `Missing page: ${id}`} onClick={() => selectDoc(id)} />) : <Row title="No internal links" />}</Section>; }}</QueryState></div>;
}
