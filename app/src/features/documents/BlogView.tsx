import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ChevronLeft, Plus } from 'lucide-react';
import type { Channel, DocumentNode } from '@/types/models';
import { services } from '@/services/container';
import { qk, useDocTree, usePosts } from '@/hooks/queries';
import { problemOf } from '@/lib/problem';
import { Button, Row } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { DocumentPage } from './DocumentPanels';
import { titleProblem, useCanEditDocuments } from './documents';

/** Drafts first, then newest published first. */
const byNewest = (a: DocumentNode, b: DocumentNode) => (a.status === b.status ? (b.publishedAt ?? b.updatedAt).localeCompare(a.publishedAt ?? a.updatedAt) : a.status === 'draft' ? -1 : 1);

/** A blog channel: posts newest first; a post opens to read (or, for editors, to edit) with its comments. */
export function BlogView({ channel }: { channel: Channel }) {
  const canEdit = useCanEditDocuments(channel.communityId);
  // Readers ask for published posts; editors' list (the channel's documents) also holds their drafts.
  const published = usePosts(channel.id, { enabled: !canEdit });
  const all = useDocTree(canEdit ? channel.id : undefined);
  const query = canEdit ? all : published;
  const [open, setOpen] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  return (
    <QueryState query={query}>
      {(posts) => {
        const sorted = [...posts].sort(byNewest);
        const post = sorted.find((p) => p.id === open);
        if (post) {
          return (
            <div className="mu-panel">
              <div style={{ padding: '4px 10px', borderBottom: '1px solid var(--mu-line)' }}><Button variant="ghost" icon={ChevronLeft} onClick={() => setOpen(null)}>All posts</Button></div>
              <DocumentPage key={post.id} node={post} nodes={sorted} channelId={channel.id} canEdit={canEdit} nestable={false} />
            </div>
          );
        }
        return (
          <div className="mu-panel mu-panel-scroll">
            {canEdit && (
              <div style={{ padding: 8, borderBottom: '1px solid var(--mu-line)' }}>
                {creating ? <NewPost channelId={channel.id} onCreated={(id) => { setCreating(false); setOpen(id); }} onCancel={() => setCreating(false)} /> : <Button icon={Plus} onClick={() => setCreating(true)}>New post</Button>}
              </div>
            )}
            {sorted.length ? (
              <ul aria-label="Posts" style={{ listStyle: 'none', margin: 0, padding: 0 }}>
                {sorted.map((p) => (
                  <li key={p.id}><Row title={p.title} onClick={() => setOpen(p.id)}
                    sub={p.publishedAt ? new Date(p.publishedAt).toLocaleDateString([], { dateStyle: 'medium' }) : 'Not published yet'}
                    trailing={p.status === 'draft' ? <span className="mu-tag" style={{ color: 'var(--mu-warn)' }}>Draft</span> : null} /></li>
                ))}
              </ul>
            ) : <StateMessage title="No posts yet" body={canEdit ? 'Write the first post with New post.' : 'Nothing has been published here yet.'} />}
          </div>
        );
      }}
    </QueryState>
  );
}

function NewPost({ channelId, onCreated, onCancel }: { channelId: string; onCreated: (id: string) => void; onCancel: () => void }) {
  const qc = useQueryClient();
  const [title, setTitle] = useState('');
  const [problem, setProblem] = useState<string | null>(null);
  const create = async () => {
    const p = titleProblem(title);
    if (p) { setProblem(p); return; }
    try {
      const made = await services().documents.createDocument(channelId, { title: title.trim() });
      await qc.invalidateQueries({ queryKey: qk.docTree(channelId) });
      onCreated(made.id);
    } catch (e) { setProblem(problemOf(e)); }
  };
  return (
    <div style={{ display: 'grid', gap: 6, fontSize: 12 }}>
      <label style={{ display: 'grid', gap: 3 }}>Title<input className="mu-input" value={title} onChange={(e) => setTitle(e.target.value)} /></label>
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <div style={{ display: 'flex', gap: 6 }}><Button variant="primary" onClick={() => void create()}>Create post</Button><Button variant="ghost" onClick={onCancel}>Cancel</Button></div>
    </div>
  );
}
