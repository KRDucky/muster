import { useEffect, useRef, useState, type MouseEvent, type RefObject } from 'react';
import type { IDockviewPanelProps } from 'dockview-react';
import { Plus } from 'lucide-react';
import type { Channel, DocumentNode } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { useChannel, useDocComments, useDocTree } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Button } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { selectDoc, useCanEditDocuments } from './documents';
import { DocumentEditor, DocumentReader } from './DocumentEditor';
import { NewPage, PageActions, Tree } from './DocumentTree';
import { DocumentComments, DocumentHistory, DocumentOutline, DocumentRelated } from './DocumentSideCards';

/** A documents channel: the tree beside the selected page, which editors edit and readers read. */
export function DocumentChannelView({ channel }: { channel: Channel }) {
  const query = useDocTree(channel.id);
  const selected = useUi((s) => s.selectedDocument);
  const canEdit = useCanEditDocuments(channel.communityId);
  const [creating, setCreating] = useState(false);
  const [filter, setFilter] = useState('');
  // The side card belongs to the channel, not the page: following a link keeps it open.
  const [sideView, setSideView] = useState<SideView | null>(null);
  // The page shown when nothing in this channel is selected becomes the selection, so the editor panel and links agree.
  // A selected page of this channel not in the tree yet (just made, refetch pending) is left alone.
  const fallback = query.data && selected?.channelId !== channel.id && !query.data.some((n) => n.id === selected?.id) ? query.data[0]?.id : undefined;
  useEffect(() => { if (fallback) selectDoc(fallback, channel.id); }, [fallback, channel.id]);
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
                : <DocumentPageWithSide key={node.id} node={node} nodes={nodes} channelId={channel.id} canEdit={canEdit} nestable view={sideView} onView={setSideView} />}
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
  // A saved layout's id that names no server (mock-era layouts) is ignored in favour of the selection.
  const docId = (params.documentId?.includes('|') ? params.documentId : undefined) ?? selected?.id ?? '';
  const channel = useChannel(selected?.channelId ?? undefined).data;
  const node = useDocTree(channel?.id).data?.find((n) => n.id === docId);
  const canEdit = useCanEditDocuments(channel?.communityId);
  if (!docId) return <StateMessage title="No document selected" body="Choose a page in a documents channel." />;
  return canEdit && node ? <DocumentEditor key={docId} docId={docId} node={node} /> : <DocumentReader key={docId} docId={docId} />;
}

type SideView = 'outline' | 'comments' | 'revisions' | 'related';

/**
 * One page: the page itself (edited or read), its history and its comments. With `side` (a documents
 * channel) the page stays in view and four header buttons switch one side card beside it; without
 * (a blog post) history and comments are tabs in place of the page.
 */
export function DocumentPage({ node, nodes, channelId, canEdit, nestable = true }: { node: DocumentNode; nodes: DocumentNode[]; channelId: string; canEdit: boolean; nestable?: boolean }) {
  return <DocumentPageTabs node={node} nodes={nodes} channelId={channelId} canEdit={canEdit} nestable={nestable} />;
}

/**
 * "Comment on selection": the text selected in `page` when the button is pressed (read on mouse
 * down, before the click moves the selection). Text selected elsewhere, or nothing, keeps the quote.
 */
function useSelectionQuote(page: RefObject<HTMLElement | null>, setAnchor: (quote: string) => void) {
  const quote = useRef('');
  return {
    onMouseDown: (e: MouseEvent) => {
      e.preventDefault();
      // The Markdown source is a textarea: its selection is not the document's.
      const field = document.activeElement;
      if (field instanceof HTMLTextAreaElement && page.current?.contains(field)) {
        quote.current = field.value.slice(field.selectionStart, field.selectionEnd);
        return;
      }
      const sel = window.getSelection();
      quote.current = sel && page.current?.contains(sel.anchorNode) ? sel.toString() : '';
    },
    take: () => {
      const text = [...quote.current.replace(/\s+/g, ' ').trim()].slice(0, 200).join('');
      if (text) setAnchor(text);
      quote.current = '';
    },
  };
}

function DocumentPageWithSide({ node, nodes, channelId, canEdit, nestable, view, onView: setView }: { node: DocumentNode; nodes: DocumentNode[]; channelId: string; canEdit: boolean; nestable: boolean; view: SideView | null; onView: (view: SideView | null) => void }) {
  const [anchor, setAnchor] = useState('');
  const comments = useDocComments(node.id).data;
  const page = useRef<HTMLDivElement>(null);
  const selection = useSelectionQuote(page, setAnchor);
  const views = [['outline', 'Outline'], ['comments', `Comments${comments?.length ? ` (${comments.length})` : ''}`], ['revisions', 'Revisions'], ['related', 'Related']] as const;
  const label = { outline: 'Outline', comments: 'Comments', revisions: 'Revisions', related: 'Related' };
  return (
    <>
      {canEdit && <PageActions node={node} nodes={nodes} channelId={channelId} nestable={nestable} />}
      <div role="toolbar" aria-label="Page side card" style={{ display: 'flex', gap: 2, alignItems: 'center', padding: '4px 10px', borderBottom: '1px solid var(--mu-line)' }}>
        <Button variant="ghost" onMouseDown={selection.onMouseDown} onClick={() => { selection.take(); setView('comments'); }}>Comment on selection</Button>
        <span style={{ flex: 1 }} />
        {views.map(([k, text]) => <button key={k} type="button" className="mu-chip" aria-pressed={view === k} onClick={() => setView(view === k ? null : k)}>{text}</button>)}
      </div>
      <div style={{ flex: 1, minHeight: 0, display: 'flex' }}>
        <div ref={page} style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column' }}>{canEdit ? <DocumentEditor docId={node.id} node={node} /> : <DocumentReader docId={node.id} />}</div>
        {view && (
          <aside aria-label={label[view]} style={{ width: 'clamp(220px, 32%, 340px)', borderLeft: '1px solid var(--mu-line)', display: 'flex', flexDirection: 'column', minHeight: 0 }}>
            {view === 'outline' && <DocumentOutline docId={node.id} />}
            {view === 'comments' && <DocumentComments docId={node.id} canEdit={canEdit} anchor={anchor} onAnchor={setAnchor} />}
            {view === 'revisions' && <DocumentHistory docId={node.id} canEdit={canEdit} />}
            {view === 'related' && <DocumentRelated docId={node.id} channelId={channelId} />}
          </aside>
        )}
      </div>
    </>
  );
}

function DocumentPageTabs({ node, nodes, channelId, canEdit, nestable }: { node: DocumentNode; nodes: DocumentNode[]; channelId: string; canEdit: boolean; nestable: boolean }) {
  const [tab, setTab] = useState<'page' | 'history' | 'comments'>('page');
  const [anchor, setAnchor] = useState('');
  const comments = useDocComments(node.id).data;
  const page = useRef<HTMLDivElement>(null);
  const selection = useSelectionQuote(page, setAnchor);
  const tabs = [['page', 'Page'], ['history', 'History'], ['comments', `Comments${comments?.length ? ` (${comments.length})` : ''}`]] as const;
  return (
    <>
      {canEdit && <PageActions node={node} nodes={nodes} channelId={channelId} nestable={nestable} />}
      <div role="tablist" aria-label="Page views" style={{ display: 'flex', gap: 2, alignItems: 'center', padding: '4px 10px', borderBottom: '1px solid var(--mu-line)' }}>
        {tabs.map(([k, label]) => <button key={k} type="button" role="tab" className="mu-chip" aria-selected={tab === k} aria-pressed={tab === k} onClick={() => setTab(k)}>{label}</button>)}
        <span style={{ flex: 1 }} />
        {tab === 'page' && (
          <Button variant="ghost" onMouseDown={selection.onMouseDown} onClick={() => { selection.take(); setTab('comments'); }}>Comment on selection</Button>
        )}
      </div>
      {tab === 'page' && <div ref={page} style={{ display: 'contents' }}>{canEdit ? <DocumentEditor docId={node.id} node={node} /> : <DocumentReader docId={node.id} />}</div>}
      {tab === 'history' && <DocumentHistory docId={node.id} canEdit={canEdit} />}
      {tab === 'comments' && <DocumentComments docId={node.id} canEdit={canEdit} anchor={anchor} onAnchor={setAnchor} />}
    </>
  );
}

/** Revisions, newest first: who saved, when and why; any one opens read-only, and editors restore one. */
