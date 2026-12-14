import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { EditorContent, useEditor, type Editor } from '@tiptap/react';
import { sanitize } from '@/lib/sanitize';
import bbobHTML from '@bbob/html';
import presetHTML5 from '@bbob/preset-html5';
import { Bold, Code2, Heading1, Heading2, ImagePlus, Italic, Link2, List, Quote, Table2, Video as YoutubeIcon } from 'lucide-react';
import type { DocumentNode } from '@/types/models';
import { services } from '@/services/container';
import { qk, useDocContent, useMeFor } from '@/hooks/queries';
import { problemOf } from '@/lib/problem';
import { useUi } from '@/stores/uiStore';
import { Button, IconButton, Segmented } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { draftKey, resolveDocumentSource, useDocumentDrafts } from '@/stores/documentDraftStore';
import { documentExtensions } from './editorExtensions';
import { docLinkTarget, md, selectDoc } from './documents';

type Mode = 'rich' | 'markdown' | 'split';
const UNCHANGED = 'Nothing changed, so there is no new revision to note.';

/**
 * Rich text (Tiptap) ⇄ Markdown source ⇄ split live preview. BBCode can be imported.
 * Unsaved edits live in the persisted draft store, so switching documents, closing the panel or
 * a server refetch never discards them. A newer server revision raises a conflict instead of overwriting.
 */
export function DocumentEditor({ docId, node }: { docId: string; node?: DocumentNode }) {
  const query = useDocContent(docId);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  // My drafts only: another account's on this device is never shown, saved or counted. None until I am known.
  const me = useMeFor(docId).data?.id;
  const key = me ? draftKey(me, docId) : null;
  const keyRef = useRef(key);
  keyRef.current = key;
  const meRef = useRef(me);
  meRef.current = me;
  const draft = useDocumentDrafts((s) => (key ? s.drafts[key] : undefined));
  const { setDraft, clearDraft } = useDocumentDrafts.getState();
  const [mode, setMode] = useState<Mode>('rich');
  const [source, setSource] = useState('');
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const savePending = useRef(false);
  const baseRevision = useRef<number | null>(null);
  const appliedServerRevision = useRef<number | null>(null);
  /** Whose text the editor holds: another account's means load again. Until then the editor is read-only. */
  const appliedKey = useRef<string | null>(null);
  const [ready, setReady] = useState(false);
  // Text changed back to what it started from holds nothing to save.
  const dirty = !!draft && draft.markdown !== draft.base;
  const noteId = useId();
  // A note belongs to one account's changes to one document: any other key reads none, from
  // its very first render (no effect that clears it a frame late, showing the last one's note).
  const [noteOf, setNoteOf] = useState<{ key: string | null; text: string }>({ key: null, text: '' });
  const note = noteOf.key === key ? noteOf.text : '';
  const setNote = (text: string) => setNoteOf({ key, text });

  const onLocalEdit = (markdown: string) => {
    // Until this document's (or account's) text and base revision are loaded, the editor still holds the last one.
    if (appliedKey.current !== keyRef.current) return;
    setSource(markdown);
    if (baseRevision.current === null || !keyRef.current) return;
    // The server text of the revision the draft builds on, so a draft changed back to it holds nothing unsaved.
    const server = qc.getQueryData<{ markdown: string; revision: number }>(qk.doc(docId));
    setDraft(keyRef.current, markdown, baseRevision.current, server?.revision === baseRevision.current ? server.markdown : undefined);
  };

  const editor = useEditor({
    extensions: documentExtensions(),
    content: '',
    editable: false,
    onUpdate: ({ editor: ed }) => onLocalEdit(getMd(ed)),
    editorProps: {
      attributes: { class: 'mu-prose', 'aria-label': 'Document editor' },
      handleClickOn: (_v, _p, n) => { const href = n.marks.find((m) => m.type.name === 'link')?.attrs.href as string | undefined; if (href?.startsWith('doc:')) { selectDoc(docLinkTarget(href.slice(4), docId)); return true; } return false; },
    },
  });

  const resolved = query.data ? resolveDocumentSource(query.data, draft) : null;

  // Apply server content once per server revision. Refetches of the same revision never touch the editor.
  useEffect(() => {
    // Not known: nothing of the last account's text stays on screen, in any view.
    if (!key) { appliedKey.current = null; editor?.setEditable(false, false); editor?.commands.setContent('', { emitUpdate: false }); setSource(''); setReady(false); return; }
    if (!query.data || !editor || !resolved) return;
    if (appliedKey.current !== key) { appliedKey.current = key; appliedServerRevision.current = null; }
    if (appliedServerRevision.current === query.data.revision) return;
    const first = appliedServerRevision.current === null;
    appliedServerRevision.current = query.data.revision;
    if (resolved.kind === 'conflict' && !first) return; // keep what the user is editing; banner asks what to do
    baseRevision.current = resolved.revision;
    editor.commands.setContent(resolved.markdown, { contentType: 'markdown', emitUpdate: false });
    editor.setEditable(true, false);
    setSource(resolved.markdown);
    setReady(true);
  }, [query.data, editor, resolved, key]);

  const save = async (publish = false) => {
    if (!query.data || !key || savePending.current || resolved?.kind === 'conflict' || tooLong) return;
    if ([...note.trim()].length > 200) { setProblem('Note: at most 200 characters'); return; }
    savePending.current = true;
    setSaving(true);
    const submittedDraft = useDocumentDrafts.getState().drafts[key];
    try {
      // Publishing unchanged text saves nothing: a save always makes a revision.
      if (dirty || !publish) {
        const saved = await services().documents.save(docId, source, baseRevision.current ?? query.data.revision, note.trim() || undefined);
        // Signed out or another account meanwhile: nothing of this save reaches what the next one sees.
        if (meRef.current !== me) return;
        const currentDraft = useDocumentDrafts.getState().drafts[key];
        // This save's note is used up, even if another document is open now (its own note is left alone).
        setNoteOf((n) => (n.key === key ? { key: null, text: '' } : n));
        // Switched to another document meanwhile: its revision is not this save's.
        if (keyRef.current === key) { baseRevision.current = saved.revision; appliedServerRevision.current = saved.revision; }
        if (currentDraft === submittedDraft) clearDraft(key);
        else if (currentDraft) setDraft(key, currentDraft.markdown, saved.revision, saved.markdown);
        qc.setQueryData(qk.doc(docId), saved);
        // The new revision is listed even if publishing it fails below.
        await qc.invalidateQueries({ queryKey: qk.revisions(docId) });
      }
      setProblem(null);
      if (publish) {
        await services().documents.publish(docId);
        await qc.invalidateQueries({ queryKey: ['docTree'] });
        await qc.invalidateQueries({ queryKey: ['posts'] });
        toast('Published.');
      }
    } catch (error) {
      // A refused save keeps the draft; a newer revision on the server raises the conflict banner.
      await qc.invalidateQueries({ queryKey: qk.doc(docId) });
      setProblem(problemOf(error));
    } finally {
      savePending.current = false;
      setSaving(false);
    }
  };
  const keepDraft = () => { if (!query.data || !key) return; setProblem(null); baseRevision.current = query.data.revision; setDraft(key, source, query.data.revision, query.data.markdown); };
  // Not while a save runs: it moves the base on, and the text shown must stay what it saves.
  const discardDraft = () => {
    if (savePending.current) return;
    if (key) clearDraft(key);
    setNote('');
    if (query.data && editor) { baseRevision.current = query.data.revision; editor.commands.setContent(query.data.markdown, { contentType: 'markdown', emitUpdate: false }); setSource(query.data.markdown); }
  };
  // Only into an editor holding my text: before that nothing inserted could be kept.
  const importBbcode = () => { if (!ready || !key) return; const text = window.prompt('Paste BBCode'); if (text && editor) editor.commands.insertContent(sanitize(bbobHTML(text, presetHTML5()))); };
  const tooLong = source.length > 100_000;
  const preview = useMemo(() => sanitize(md.render(source)), [source]);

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
            {mode === 'rich' && tools.map(([Icon, label, run]) => <IconButton key={label} icon={Icon} label={label} disabled={!ready} onClick={run} />)}
            {mode === 'rich' && <Button variant="ghost" disabled={!ready} onClick={importBbcode}>Import BBCode</Button>}
            <span style={{ flex: 1 }} />
            <span className="mu-tag" style={{ color: node?.status === 'draft' || dirty ? 'var(--mu-warn)' : 'var(--mu-ok)' }}>{dirty ? 'Unsaved changes' : node?.status === 'draft' ? 'Draft' : 'Published'}</span>
            {dirty && <Button variant="ghost" disabled={saving} onClick={() => { if (window.confirm('Discard your unsaved changes to this document?')) discardDraft(); }}>Discard</Button>}
            {/* Publishing unchanged text makes no revision, so there is nothing to note. */}
            <input className="mu-input" style={{ width: 170 }} aria-label="Note for this revision" placeholder={dirty ? 'Note (optional)' : 'Nothing changed'} value={dirty ? note : ''} disabled={!dirty}
              aria-describedby={dirty ? undefined : `${noteId}-unchanged`} title={dirty ? undefined : UNCHANGED} onChange={(e) => setNote(e.target.value)} />
            {!dirty && <span id={`${noteId}-unchanged`} hidden>{UNCHANGED}</span>}
            <Button disabled={!dirty || saving || tooLong || resolved?.kind === 'conflict'} onClick={() => void save()}>Save</Button>
            {node?.status !== 'published' && <Button variant="primary" disabled={saving || tooLong || resolved?.kind === 'conflict'} onClick={() => void save(true)}>Publish</Button>}
          </div>
          {(problem || tooLong) && <p role="alert" className="mu-error-text" style={{ padding: '6px 10px', fontSize: 12, borderBottom: '1px solid var(--mu-line)' }}>{tooLong ? 'Too long: at most 100 000 characters' : problem}</p>}
          {resolved?.kind === 'conflict' && (
            <div role="alert" style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)', background: 'oklch(0.8 0.12 80 / 0.12)', fontSize: 12 }}>
              <span style={{ flex: 1 }}>Someone saved revision {resolved.serverRevision} while you were editing revision {resolved.revision}. Your changes are kept as a draft.</span>
              <Button onClick={keepDraft}>Keep my draft</Button>
              <Button variant="danger" disabled={saving} onClick={() => { if (window.confirm('Discard your draft and load the latest revision?')) discardDraft(); }}>Load latest</Button>
            </div>
          )}
          <div style={{ flex: 1, minHeight: 0, display: 'flex' }}>
            {mode !== 'rich' && <textarea aria-label="Markdown source" spellCheck={false} readOnly={!ready} value={source} onChange={(e) => onLocalEdit(e.target.value)} style={{ flex: 1, minWidth: 0, border: 0, borderRight: '1px solid var(--mu-line)', resize: 'none', outline: 'none', padding: '16px 18px', background: 'var(--mu-bg-0)', fontFamily: 'var(--mu-font-mono)', fontSize: 12.5, lineHeight: 1.65 }} />}
            {mode === 'rich' && <div className="mu-panel-scroll"><EditorContent editor={editor} /></div>}
            {mode === 'split' && <div className="mu-panel-scroll mu-prose" dangerouslySetInnerHTML={{ __html: preview }} />}
          </div>
        </div>
      )}
    </QueryState>
  );
}

const getMd = (ed: Editor): string => ed.getMarkdown();

/** A rendered document, for readers. */
export function DocumentReader({ docId }: { docId: string }) {
  const query = useDocContent(docId);
  return <div className="mu-panel-scroll" style={{ padding: '16px 22px' }}><QueryState query={query} isEmpty={(c) => !c.markdown} empty={{ title: 'This page is empty', body: 'Nothing has been written here yet.' }}>{(c) => <article className="mu-prose" style={{ maxWidth: 760 }} dangerouslySetInnerHTML={{ __html: sanitize(md.render(c.markdown)) }} />}</QueryState></div>;
}
