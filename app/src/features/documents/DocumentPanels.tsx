import { useEffect, useMemo, useRef, useState, type JSX } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { EditorContent, useEditor, type Editor } from '@tiptap/react';
import MarkdownIt from 'markdown-it';
import DOMPurify from 'dompurify';
import bbobHTML from '@bbob/html';
import presetHTML5 from '@bbob/preset-html5';
import type { IDockviewPanelProps } from 'dockview-react';
import { Bold, Code2, FileText, Plus, Folder, Heading1, Heading2, ImagePlus, Italic, Link2, List, Quote, Table2, Video as YoutubeIcon } from 'lucide-react';
import type { Channel, DocumentNode } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { services } from '@/services/container';
import { qk, useChannel, useDocComments, useDocContent, useDocTree, useMyPermissions, useRevisions, useUsers } from '@/hooks/queries';
import { can } from '@/lib/permissions';
import { problemOf } from '@/lib/problem';
import { useChannelsOfType } from '@/features/calendar/calendars';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { resolveDocumentSource, useDocumentDrafts } from '@/stores/documentDraftStore';
import { documentExtensions } from './editorExtensions';

const md = new MarkdownIt({ html: false, linkify: true });
type Mode = 'rich' | 'markdown' | 'split';

const useSelectedDoc = () => useUi((s) => s.selectedDocument?.id ?? '');
const selectDoc = (id: string, channelId: string | null = useUi.getState().selectedDocument?.channelId ?? null) => useUi.getState().set({ selectedDocument: { id, channelId } });
/** A document title: 1–120 characters on one line (API.md "Documents"). */
export function titleProblem(title: string): string | null {
  if (!title.trim()) return 'A title is required';
  if (/[\r\n]/.test(title)) return 'One line only';
  if ([...title].length > 120) return 'At most 120 characters';
  return null;
}

/**
 * Rich text (Tiptap) ⇄ Markdown source ⇄ split live preview. BBCode can be imported.
 * Unsaved edits live in the persisted draft store, so switching documents, closing the panel or
 * a server refetch never discards them. A newer server revision raises a conflict instead of overwriting.
 */
export function DocumentEditor({ docId, node }: { docId: string; node?: DocumentNode }) {
  const query = useDocContent(docId);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const draft = useDocumentDrafts((s) => s.drafts[docId]);
  const { setDraft, clearDraft } = useDocumentDrafts.getState();
  const [mode, setMode] = useState<Mode>('rich');
  const [source, setSource] = useState('');
  const [saving, setSaving] = useState(false);
  const [note, setNote] = useState('');
  const [problem, setProblem] = useState<string | null>(null);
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
    if (!query.data || savePending.current || resolved?.kind === 'conflict' || tooLong) return;
    if ([...note].length > 200) { setProblem('Note: at most 200 characters'); return; }
    savePending.current = true;
    setSaving(true);
    const submittedDraft = useDocumentDrafts.getState().drafts[docId];
    try {
      // Publishing unchanged text saves nothing: a save always makes a revision.
      if (dirty || !publish) {
        const saved = await services().documents.save(docId, source, baseRevision.current ?? query.data.revision, note.trim() || undefined);
        setNote('');
        const currentDraft = useDocumentDrafts.getState().drafts[docId];
        baseRevision.current = saved.revision;
        appliedServerRevision.current = saved.revision;
        if (currentDraft === submittedDraft) clearDraft(docId);
        else if (currentDraft) setDraft(docId, currentDraft.markdown, saved.revision);
        qc.setQueryData(qk.doc(docId), saved);
      }
      setProblem(null);
      if (publish) {
        await services().documents.publish(docId);
        await qc.invalidateQueries({ queryKey: ['docTree'] });
        toast('Published.');
      }
      await qc.invalidateQueries({ queryKey: qk.revisions(docId) });
    } catch (error) {
      // A refused save keeps the draft; a newer revision on the server raises the conflict banner.
      await qc.invalidateQueries({ queryKey: qk.doc(docId) });
      setProblem(problemOf(error));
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
  const tooLong = source.length > 100_000;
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
    [Link2, 'Insert link', () => { const href = window.prompt('Link address (https://…)'); if (href && URL.canParse(href) && /^https?:$/.test(new URL(href).protocol)) editor.chain().focus().setLink({ href }).run(); }],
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
            <input className="mu-input" style={{ width: 170 }} aria-label="Note for this revision" placeholder="Note (optional)" value={note} onChange={(e) => setNote(e.target.value)} />
            <Button disabled={!dirty || saving || tooLong || resolved?.kind === 'conflict'} onClick={() => void save()}>Save</Button>
            {node?.status !== 'published' && <Button variant="primary" disabled={saving || tooLong || resolved?.kind === 'conflict'} onClick={() => void save(true)}>Publish</Button>}
          </div>
          {(problem || tooLong) && <p role="alert" style={{ margin: 0, padding: '6px 10px', color: 'var(--mu-err)', fontSize: 12, borderBottom: '1px solid var(--mu-line)' }}>{tooLong ? 'Too long: at most 100 000 characters' : problem}</p>}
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

/** Whether I may edit documents in a channel: `documents.edit` in its community (the server has the last word). */
function useCanEditDocuments(communityId: string | null | undefined) {
  return can(useMyPermissions(communityId).data, 'documents.edit');
}

/** A rendered document, for readers. */
function DocumentReader({ docId }: { docId: string }) {
  const query = useDocContent(docId);
  return <div className="mu-panel-scroll" style={{ padding: '16px 22px' }}><QueryState query={query} isEmpty={(c) => !c.markdown} empty={{ title: 'This page is empty', body: 'Nothing has been written here yet.' }}>{(c) => <article className="mu-prose" style={{ maxWidth: 760 }} dangerouslySetInnerHTML={{ __html: DOMPurify.sanitize(md.render(c.markdown)) }} />}</QueryState></div>;
}

/** Pages below `id`, at any depth. */
const below = (nodes: DocumentNode[], id: string): Set<string> => {
  const out = new Set<string>();
  for (let grew = true; grew;) { grew = false; for (const n of nodes) if (n.parentId && (n.parentId === id || out.has(n.parentId)) && !out.has(n.id)) { out.add(n.id); grew = true; } }
  return out;
};

/** Rename, move, unpublish and delete one page (editors). Publishing is in the editor, after saving. */
function PageActions({ node, nodes, channelId }: { node: DocumentNode; nodes: DocumentNode[]; channelId: string }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState<'rename' | 'move' | null>(null);
  const [title, setTitle] = useState(node.title);
  const [parent, setParent] = useState(node.parentId ?? '');
  const [problem, setProblem] = useState<string | null>(null);
  const excluded = below(nodes, node.id).add(node.id);
  const refresh = async () => { await qc.invalidateQueries({ queryKey: qk.docTree(channelId) }); await qc.invalidateQueries({ queryKey: qk.doc(node.id) }); };
  const run = async (work: () => Promise<unknown>) => { try { await work(); setProblem(null); setOpen(null); } catch (e) { setProblem(problemOf(e)); } await refresh(); };
  const rename = () => { const p = titleProblem(title); if (p) { setProblem(p); return; } void run(() => services().documents.updateDocument(node.id, { title: title.trim() })); };
  const remove = () => {
    if (!window.confirm(`Delete “${node.title}” and the pages below it? This cannot be undone.`)) return;
    void run(async () => { await services().documents.deleteDocument(node.id); useUi.getState().set({ selectedDocument: null }); });
  };
  return (
    <div style={{ display: 'grid', gap: 6, padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }}>
      <div style={{ display: 'flex', gap: 6, alignItems: 'center', flexWrap: 'wrap' }}>
        <strong style={{ flex: 1, minWidth: 0 }}>{node.title}</strong>
        <Button variant="ghost" onClick={() => { setTitle(node.title); setOpen(open === 'rename' ? null : 'rename'); }}>Rename</Button>
        <Button variant="ghost" onClick={() => { setParent(node.parentId ?? ''); setOpen(open === 'move' ? null : 'move'); }}>Move</Button>
        {node.status === 'published' && <Button variant="ghost" onClick={() => void run(() => services().documents.updateDocument(node.id, { status: 'draft' }))}>Unpublish</Button>}
        <Button variant="danger" onClick={remove}>Delete</Button>
      </div>
      {open === 'rename' && <div style={{ display: 'flex', gap: 6 }}><input className="mu-input" style={{ flex: 1 }} aria-label="New title" value={title} onChange={(e) => setTitle(e.target.value)} /><Button variant="primary" onClick={rename}>Save title</Button></div>}
      {open === 'move' && (
        <div style={{ display: 'flex', gap: 6 }}>
          <select className="mu-input" style={{ flex: 1 }} aria-label="Move under" value={parent} onChange={(e) => setParent(e.target.value)}>
            <option value="">Top level</option>
            {nodes.filter((n) => !excluded.has(n.id)).map((n) => <option key={n.id} value={n.id}>{n.title}</option>)}
          </select>
          <Button variant="primary" onClick={() => void run(() => services().documents.updateDocument(node.id, { parentId: parent || null }))}>Move page</Button>
        </div>
      )}
      {problem && <p role="alert" style={{ margin: 0, color: 'var(--mu-err)', fontSize: 12 }}>{problem}</p>}
    </div>
  );
}

function NewPage({ nodes, channelId, onDone }: { nodes: DocumentNode[]; channelId: string; onDone: () => void }) {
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
      <label style={{ display: 'grid', gap: 3 }}>Under<select className="mu-input" value={nodes.some((n) => n.id === parent) ? parent : ''} onChange={(e) => setParent(e.target.value)}><option value="">Top level</option>{nodes.map((n) => <option key={n.id} value={n.id}>{n.title}</option>)}</select></label>
      {problem && <p role="alert" style={{ margin: 0, color: 'var(--mu-err)' }}>{problem}</p>}
      <div style={{ display: 'flex', gap: 6 }}><Button variant="primary" onClick={() => void create()}>Create page</Button><Button variant="ghost" onClick={onDone}>Cancel</Button></div>
    </div>
  );
}

function Tree({ nodes, current, channelId }: { nodes: DocumentNode[]; current: string; channelId: string }) {
  const drafts = useDocumentDrafts((s) => s.drafts);
  const known = new Set(nodes.map((n) => n.id));
  // A page whose parent I can't see (a draft, for readers) shows at the top level.
  const parentOf = (n: DocumentNode) => (n.parentId && known.has(n.parentId) ? n.parentId : null);
  const render = (parent: string | null, depth: number): JSX.Element[] => nodes.filter((n) => parentOf(n) === parent).flatMap((n) => [
    <div key={n.id} data-depth={depth}>
      <Row indent={depth * 14} selected={n.id === current} onClick={() => selectDoc(n.id, channelId)} leading={nodes.some((c) => parentOf(c) === n.id) ? <Folder size={15} aria-hidden /> : <FileText size={15} aria-hidden />}
        title={n.title} trailing={drafts[n.id] ? <span className="mu-tag" style={{ color: 'var(--mu-warn)' }}>Unsaved</span> : n.status === 'draft' ? <span className="mu-tag">Draft</span> : null} />
    </div>,
    ...render(n.id, depth + 1),
  ]);
  return <nav aria-label="Documents">{render(null, 0)}</nav>;
}

/** A documents channel: the tree beside the selected page, which editors edit and readers read. */
export function DocumentChannelView({ channel }: { channel: Channel }) {
  const query = useDocTree(channel.id);
  const selected = useUi((s) => s.selectedDocument);
  const canEdit = useCanEditDocuments(channel.communityId);
  const [creating, setCreating] = useState(false);
  const [filter, setFilter] = useState('');
  return (
    <QueryState query={query}>
      {(nodes) => {
        const docId = selected && nodes.some((n) => n.id === selected.id) ? selected.id : nodes[0]?.id;
        const node = nodes.find((n) => n.id === docId);
        const shown = filter ? nodes.filter((n) => n.title.toLowerCase().includes(filter.toLowerCase())).map((n) => ({ ...n, parentId: null })) : nodes;
        return (
          <div className="mu-panel" style={{ flexDirection: 'row' }}>
            <div style={{ width: 'clamp(160px, 26%, 240px)', borderRight: '1px solid var(--mu-line)', overflow: 'auto', display: 'flex', flexDirection: 'column' }}>
              <div style={{ display: 'flex', gap: 4, padding: 8 }}>
                <input className="mu-input" style={{ flex: 1, minWidth: 0 }} aria-label="Search documents" placeholder="Search" value={filter} onChange={(e) => setFilter(e.target.value)} />
                {canEdit && <Button icon={Plus} onClick={() => setCreating(!creating)}>New page</Button>}
              </div>
              {creating && <NewPage nodes={nodes} channelId={channel.id} onDone={() => setCreating(false)} />}
              <Tree nodes={shown} current={docId ?? ''} channelId={channel.id} />
            </div>
            <div style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column' }}>
              {!node ? <StateMessage title="No pages yet" body={canEdit ? 'Create the first page with New page.' : 'Nothing has been published here yet.'} />
                : canEdit ? <><PageActions key={node.id} node={node} nodes={nodes} channelId={channel.id} /><DocumentEditor key={node.id} docId={node.id} node={node} /></>
                : <DocumentReader key={node.id} docId={node.id} />}
            </div>
          </div>
        );
      }}
    </QueryState>
  );
}

/** Workspace panel: the selected document, editable when I may edit its channel. */
export function DocumentEditorPanel({ params }: IDockviewPanelProps<ModuleParams>) {
  const selected = useUi((s) => s.selectedDocument);
  const docId = params.documentId ?? selected?.id ?? '';
  const channel = useChannel(selected?.channelId ?? undefined).data;
  const node = useDocTree(channel?.id).data?.find((n) => n.id === docId);
  const canEdit = useCanEditDocuments(channel?.communityId);
  if (!docId) return <StateMessage title="No document selected" body="Choose a page in a documents channel." />;
  return canEdit && node ? <DocumentEditor key={docId} docId={docId} node={node} /> : <DocumentReader key={docId} docId={docId} />;
}

/** Workspace panel: one documents channel, chosen from mine. */
export function DocumentTreePanel() {
  const channels = useChannelsOfType('documents');
  const [picked, setPicked] = useState(() => useUi.getState().selectedDocument?.channelId ?? '');
  const chosen = channels.find((c) => c.channel.id === picked) ?? channels[0];
  return (
    <div className="mu-panel">
      <label style={{ display: 'flex', gap: 6, alignItems: 'center', padding: 8, fontSize: 12 }}>Documents channel
        <select className="mu-input" value={chosen?.channel.id ?? ''} onChange={(e) => setPicked(e.target.value)}>
          {channels.map((c) => <option key={c.channel.id} value={c.channel.id}>{c.channel.name} · {c.community.name}</option>)}
        </select>
      </label>
      {chosen ? <DocumentChannelView key={chosen.channel.id} channel={chosen.channel} /> : <StateMessage title="No documents channels" body="None of your communities has a documents channel yet." />}
    </div>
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
  const tree = useDocTree(useUi((s) => s.selectedDocument?.channelId ?? undefined)).data ?? [];
  return <div className="mu-panel mu-panel-scroll"><QueryState query={content}>{(c) => { const links = [...c.markdown.matchAll(/\]\(doc:([\w-]+)\)/g)].map((m) => m[1]!); return <Section label="Links from this page">{links.length ? links.map((id) => <Row key={id} title={tree.find((n) => n.id === id)?.title ?? `Missing page: ${id}`} onClick={() => selectDoc(id)} />) : <Row title="No internal links" />}</Section>; }}</QueryState></div>;
}
