import { useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import MarkdownIt from 'markdown-it';
import DOMPurify from 'dompurify';
import { Check } from 'lucide-react';
import type { Channel } from '@/types/models';
import { services } from '@/services/container';
import { qk, useChannelPage, useMyPermissions, useUsers } from '@/hooks/queries';
import { can } from '@/lib/permissions';
import { problemOf } from '@/lib/problem';
import { ApiError } from '@/services/http/client';
import { Button, Row, Section } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';

const md = new MarkdownIt({ html: false, linkify: true });
const LIMIT = 100_000;

/** A welcome or rules channel's page. Members accept the rules they read; managers edit the page. */
export function PageView({ channel }: { channel: Channel }) {
  const query = useChannelPage(channel.id);
  const canManage = can(useMyPermissions(channel.communityId).data, 'channels.manage');
  const qc = useQueryClient();
  const [editing, setEditing] = useState<{ text: string; base: number } | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: qk.page(channel.id) });
  const save = async () => {
    if (!editing) return;
    if (editing.text.length > LIMIT) { setProblem('Too long: at most 100 000 characters'); return; }
    try {
      await services().pages.savePage(channel.id, editing.text, editing.base);
      setEditing(null); setProblem(null);
    } catch (e) {
      if (e instanceof ApiError && e.code === 'revision_conflict') {
        // Their change is on the server now: saving again replaces it knowingly, Cancel shows it.
        const latest = await services().pages.getPage(channel.id).catch(() => null);
        setEditing({ text: editing.text, base: latest?.revision ?? editing.base });
        setProblem('Someone changed this page; your text is kept. Save again to replace their version, or Cancel to see it.');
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
            {problem && <p role="alert" style={{ margin: 0, color: 'var(--mu-err)' }}>{problem}</p>}
            {editing ? (
              <>
                <textarea className="mu-input" aria-label="Page text" spellCheck rows={18} value={editing.text} onChange={(e) => setEditing({ ...editing, text: e.target.value })} style={{ fontFamily: 'var(--mu-mono, monospace)' }} />
                <div style={{ display: 'flex', gap: 6 }}><Button variant="primary" onClick={() => void save()}>Save page</Button><Button variant="ghost" onClick={() => { setEditing(null); setProblem(null); }}>Cancel</Button></div>
              </>
            ) : (
              <>
                {canManage && <div><Button onClick={() => setEditing({ text: page.markdown, base: page.revision })}>{page.revision ? 'Edit page' : 'Write page'}</Button></div>}
                {page.revision === 0 || !page.markdown ? <StateMessage title="Nothing here yet" body={canManage ? 'Write this page with Write page.' : 'Moderators have not written this page yet.'} />
                  : <article className="mu-prose" dangerouslySetInnerHTML={{ __html: DOMPurify.sanitize(md.render(page.markdown)) }} />}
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
