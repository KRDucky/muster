import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useEffect, useMemo, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { EditorContent, useEditor } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import Link from '@tiptap/extension-link';
import Image from '@tiptap/extension-image';
import Youtube from '@tiptap/extension-youtube';
import { Table, TableRow, TableCell, TableHeader } from '@tiptap/extension-table';
import { Markdown } from '@tiptap/markdown';
import MarkdownIt from 'markdown-it';
import DOMPurify from 'dompurify';
import bbobHTML from '@bbob/html';
import presetHTML5 from '@bbob/preset-html5';
import { Bold, Code2, FileText, Folder, Heading1, Heading2, ImagePlus, Italic, Link2, List, Quote, Table2, Video as YoutubeIcon } from 'lucide-react';
import { services } from '@/services/container';
import { qk, useDocComments, useDocContent, useDocTree, useRevisions, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
const md = new MarkdownIt({ html: false, linkify: true });
const useSelectedDoc = () => useUi((s) => s.selectedDocumentId);
const selectDoc = (id) => useUi.getState().set({ selectedDocumentId: id });
/** Rich text (Tiptap) ⇄ Markdown source ⇄ split live preview. BBCode can be imported. */
export function DocumentEditor({ docId }) {
    const query = useDocContent(docId);
    const tree = useDocTree().data ?? [];
    const node = tree.find((n) => n.id === docId);
    const qc = useQueryClient();
    const toast = useUi((s) => s.toast);
    const [mode, setMode] = useState('rich');
    const [source, setSource] = useState('');
    const [dirty, setDirty] = useState(false);
    const editor = useEditor({
        extensions: [StarterKit.configure({ link: false }), Link.configure({ openOnClick: false }), Image, Youtube.configure({ nocookie: true }), Table.configure({ resizable: true }), TableRow, TableHeader, TableCell, Markdown.configure({ markedOptions: { gfm: true } })],
        content: '',
        onUpdate: ({ editor: ed }) => { setSource(getMd(ed)); setDirty(true); },
        editorProps: {
            attributes: { class: 'mu-prose', 'aria-label': 'Document editor' },
            handleClickOn: (_v, _p, n) => { const href = n.marks.find((m) => m.type.name === 'link')?.attrs.href; if (href?.startsWith('doc:')) {
                selectDoc(href.slice(4));
                return true;
            } return false; },
        },
    });
    useEffect(() => { if (query.data && editor) {
        editor.commands.setContent(query.data.markdown, { contentType: 'markdown', emitUpdate: false });
        setSource(query.data.markdown);
        setDirty(false);
    } }, [query.data, editor]);
    const save = async () => { if (!query.data)
        return; await services().documents.save(docId, source, query.data.revision); setDirty(false); await qc.invalidateQueries({ queryKey: qk.doc(docId) }); };
    const publish = async () => { await save(); await services().documents.publish(docId); await qc.invalidateQueries({ queryKey: qk.docTree() }); await qc.invalidateQueries({ queryKey: qk.revisions(docId) }); toast('Published. Followers were notified.'); };
    const importBbcode = () => { const text = window.prompt('Paste BBCode'); if (text && editor)
        editor.commands.insertContent(DOMPurify.sanitize(bbobHTML(text, presetHTML5()))); };
    const preview = useMemo(() => DOMPurify.sanitize(md.render(source)), [source]);
    if (!editor)
        return null;
    const tools = [
        [Heading1, 'Heading 1', () => editor.chain().focus().toggleHeading({ level: 1 }).run()],
        [Heading2, 'Heading 2', () => editor.chain().focus().toggleHeading({ level: 2 }).run()],
        [Bold, 'Bold', () => editor.chain().focus().toggleBold().run()],
        [Italic, 'Italic', () => editor.chain().focus().toggleItalic().run()],
        [List, 'Bullet list', () => editor.chain().focus().toggleBulletList().run()],
        [Quote, 'Quote', () => editor.chain().focus().toggleBlockquote().run()],
        [Code2, 'Code block', () => editor.chain().focus().toggleCodeBlock().run()],
        [Table2, 'Insert table', () => editor.chain().focus().insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run()],
        [ImagePlus, 'Embed image', () => { const src = window.prompt('Image URL'); if (src)
                editor.chain().focus().setImage({ src }).run(); }],
        [YoutubeIcon, 'Embed video', () => { const src = window.prompt('Video URL'); if (src)
                editor.commands.setYoutubeVideo({ src }); }],
        [Link2, 'Link to document', () => { const id = window.prompt('Document id (e.g. comms) or URL'); if (id)
                editor.chain().focus().setLink({ href: /^https?:/.test(id) ? id : `doc:${id}` }).run(); }],
    ];
    return (_jsx(QueryState, { query: query, children: () => (_jsxs("div", { className: "mu-panel", children: [_jsxs("div", { role: "toolbar", "aria-label": "Formatting", style: { display: 'flex', flexWrap: 'wrap', gap: 2, alignItems: 'center', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }, children: [_jsx(Segmented, { label: "Editor mode", value: mode, onChange: (m) => { if (m === 'rich' && mode !== 'rich')
                                editor.commands.setContent(source, { contentType: 'markdown', emitUpdate: false }); setMode(m); }, options: [{ value: 'rich', label: 'Rich text' }, { value: 'markdown', label: 'Markdown' }, { value: 'split', label: 'Split preview' }] }), _jsx("span", { style: { width: 8 } }), mode === 'rich' && tools.map(([Icon, label, run]) => _jsx(IconButton, { icon: Icon, label: label, onClick: run }, label)), mode === 'rich' && _jsx(Button, { variant: "ghost", onClick: importBbcode, children: "Import BBCode" }), _jsx("span", { style: { flex: 1 } }), _jsx("span", { className: "mu-tag", style: { color: node?.status === 'draft' || dirty ? 'var(--mu-warn)' : 'var(--mu-ok)' }, children: dirty ? 'Unsaved changes' : node?.status === 'draft' ? 'Draft' : 'Published' }), _jsx(Button, { disabled: !dirty, onClick: () => void save(), children: "Save" }), _jsx(Button, { variant: "primary", onClick: () => void publish(), children: "Publish" })] }), _jsxs("div", { style: { flex: 1, minHeight: 0, display: 'flex' }, children: [mode !== 'rich' && _jsx("textarea", { "aria-label": "Markdown source", spellCheck: false, value: source, onChange: (e) => { setSource(e.target.value); setDirty(true); }, style: { flex: 1, minWidth: 0, border: 0, borderRight: '1px solid var(--mu-line)', resize: 'none', outline: 'none', padding: '16px 18px', background: 'var(--mu-bg-0)', fontFamily: 'var(--mu-font-mono)', fontSize: 12.5, lineHeight: 1.65 } }), mode === 'rich' && _jsx("div", { className: "mu-panel-scroll", children: _jsx(EditorContent, { editor: editor }) }), mode === 'split' && _jsx("div", { className: "mu-panel-scroll mu-prose", dangerouslySetInnerHTML: { __html: preview } })] })] })) }));
}
const getMd = (ed) => ed.getMarkdown();
export function DocumentEditorPanel({ params }) {
    const selected = useSelectedDoc();
    return _jsx(DocumentEditor, { docId: params.documentId ?? selected }, params.documentId ?? selected);
}
function Tree({ nodes, current, space }) {
    const render = (parent, depth) => nodes.filter((n) => n.parentId === parent && (!space || n.spaceId === space)).flatMap((n) => [
        _jsx(Row, { indent: depth * 14, selected: n.id === current, onClick: () => selectDoc(n.id), leading: nodes.some((c) => c.parentId === n.id) ? _jsx(Folder, { size: 15, "aria-hidden": true }) : _jsx(FileText, { size: 15, "aria-hidden": true }), title: n.title, trailing: n.status === 'draft' ? _jsx("span", { className: "mu-tag", style: { color: 'var(--mu-warn)' }, children: "Draft" }) : null }, n.id),
        ...render(n.id, depth + 1),
    ]);
    return _jsx("nav", { "aria-label": "Documents", children: render(null, 0) });
}
export function DocumentTreePanel() {
    const query = useDocTree();
    const current = useSelectedDoc();
    const [q, setQ] = useState('');
    return (_jsxs("div", { className: "mu-panel", children: [_jsx("div", { style: { padding: 8 }, children: _jsx("input", { className: "mu-input", style: { width: '100%' }, "aria-label": "Search documents", placeholder: "Search documents", value: q, onChange: (e) => setQ(e.target.value) }) }), _jsx("div", { className: "mu-panel-scroll", children: _jsx(QueryState, { query: query, children: (nodes) => _jsx(Tree, { nodes: q ? nodes.filter((n) => n.title.toLowerCase().includes(q.toLowerCase())).map((n) => ({ ...n, parentId: null })) : nodes, current: current }) }) })] }));
}
/** Document channel = tree + editor in one panel, scoped to the channel's space. */
export function DocumentChannelView({ spaceId }) {
    const query = useDocTree(spaceId);
    const current = useSelectedDoc();
    return (_jsx(QueryState, { query: query, isEmpty: (n) => n.length === 0, empty: { title: 'No documents yet', body: 'Create the first page from a template.' }, children: (nodes) => {
            const docId = nodes.some((n) => n.id === current) ? current : nodes[0].id;
            return _jsxs("div", { className: "mu-panel", style: { flexDirection: 'row' }, children: [_jsx("div", { style: { width: 'clamp(160px, 26%, 240px)', borderRight: '1px solid var(--mu-line)', overflow: 'auto' }, children: _jsx(Tree, { nodes: nodes, current: docId, space: spaceId }) }), _jsx("div", { style: { flex: 1, minWidth: 0 }, children: _jsx(DocumentEditor, { docId: docId }, docId) })] });
        } }));
}
export function DocumentOutlinePanel() {
    const query = useDocContent(useSelectedDoc());
    return _jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: query, children: (c) => { const hs = [...c.markdown.matchAll(/^(#{1,3}) (.+)$/gm)]; return hs.length ? _jsx("nav", { "aria-label": "Table of contents", children: hs.map((h, i) => _jsx(Row, { indent: (h[1].length - 1) * 14, title: h[2] }, i)) }) : _jsx(StateMessage, { title: "No headings", body: "Add headings to build a table of contents." }); } }) });
}
export function DocumentRevisionsPanel() {
    const docId = useSelectedDoc();
    const query = useRevisions(docId);
    const qc = useQueryClient();
    return _jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: query, children: (revs) => _jsx(Section, { label: "Revision history", children: revs.map((r, i) => _jsx(Row, { title: `Revision ${r.revision}${i === 0 ? ' · current' : ''}`, sub: `${r.authorId} · ${new Date(r.createdAt).toLocaleDateString()} · ${r.note}`, trailing: i > 0 ? _jsx(Button, { onClick: async () => { if (window.confirm(`Restore revision ${r.revision}? The current text is kept as a new revision.`)) {
                            await services().documents.restoreRevision(docId, r.revision);
                            await qc.invalidateQueries({ queryKey: qk.doc(docId) });
                        } }, children: "Restore" }) : null }, r.revision)) }) }) });
}
export function DocumentCommentsPanel() {
    const docId = useSelectedDoc();
    const query = useDocComments(docId);
    const authors = useUsers(query.data?.map((c) => c.authorId) ?? []).data ?? [];
    const qc = useQueryClient();
    const [text, setText] = useState('');
    const add = async () => { if (!text.trim())
        return; await services().documents.addComment(docId, 'Document', text.trim()); setText(''); await qc.invalidateQueries({ queryKey: qk.comments(docId) }); };
    return (_jsxs("div", { className: "mu-panel", children: [_jsx("div", { className: "mu-panel-scroll", children: _jsx(QueryState, { query: query, isEmpty: (c) => !c.length, empty: { title: 'No comments', body: 'Start a discussion on this document.' }, children: (cs) => _jsx(_Fragment, { children: cs.map((c) => _jsx(Row, { leading: _jsx(Avatar, { name: authors.find((a) => a.id === c.authorId)?.displayName ?? c.authorId }), title: c.body, sub: `on “${c.anchor}”` }, c.id)) }) }) }), _jsxs("div", { style: { display: 'flex', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)' }, children: [_jsx("input", { className: "mu-input", style: { flex: 1 }, "aria-label": "Add a comment", placeholder: "Add a comment", value: text, onChange: (e) => setText(e.target.value), onKeyDown: (e) => e.key === 'Enter' && void add() }), _jsx(Button, { variant: "primary", onClick: () => void add(), children: "Comment" })] })] }));
}
export function DocumentRelatedPanel() {
    const docId = useSelectedDoc();
    const content = useDocContent(docId);
    const tree = useDocTree().data ?? [];
    return _jsx("div", { className: "mu-panel mu-panel-scroll", children: _jsx(QueryState, { query: content, children: (c) => { const links = [...c.markdown.matchAll(/\]\(doc:([\w-]+)\)/g)].map((m) => m[1]); return _jsx(Section, { label: "Links from this page", children: links.length ? links.map((id) => _jsx(Row, { title: tree.find((n) => n.id === id)?.title ?? `Missing page: ${id}`, onClick: () => selectDoc(id) }, id)) : _jsx(Row, { title: "No internal links" }) }); } }) });
}
