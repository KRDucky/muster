import type { IDockviewPanelProps } from 'dockview-react';
import { MessagesSquare } from 'lucide-react';
import type { Channel, ForumSummary, GameGroup, Id } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { useChannels, useForumSummaries, useGroups, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { openChannel } from '@/features/workspaces/actions';

export interface BoardForum { channel: Channel; summary: ForumSummary }
export interface BoardSection { id: Id; name: string; forums: BoardForum[] }
export interface BoardArea { id: Id; name: string; sections: BoardSection[] }

const isLoose = (id: Id) => id.endsWith('#uncategorized');

/**
 * The forum board, as Guilded built one: areas are the community's groups (and its community-wide part),
 * sections their categories ("Other forums" for forum channels outside one), sub-forums the forum channels.
 * Only forum channels in `channels` (those the member can view) are kept; empty sections and areas go.
 */
export function buildBoard(groups: GameGroup[], channels: Channel[], summaries: ForumSummary[]): BoardArea[] {
  const byId = new Map(channels.map((c) => [c.id, c]));
  const summaryOf = (c: Channel): ForumSummary => summaries.find((s) => s.channelId === c.id)
    ?? { channelId: c.id, archived: c.archived, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null };
  return groups.map((g) => {
    const sections = [...g.categories.filter((c) => !isLoose(c.id)), ...g.categories.filter((c) => isLoose(c.id))].map((cat) => ({
      id: cat.id,
      name: isLoose(cat.id) ? 'Other forums' : cat.name,
      forums: cat.channelIds.map((id) => byId.get(id)).filter((c): c is Channel => c?.type === 'forum').map((channel) => ({ channel, summary: summaryOf(channel) })),
    })).filter((s) => s.forums.length);
    return { id: g.id, name: g.name, sections };
  }).filter((a) => a.sections.length);
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;
const when = (iso: string) => new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });

/** A community's forums board: areas, sections and sub-forums with their counts and latest thread. */
export function ForumBoard({ communityId }: { communityId: Id }) {
  const groups = useGroups(communityId);
  const channels = useChannels(communityId);
  const summaries = useForumSummaries(communityId);
  const authorIds = [...new Set((summaries.data ?? []).flatMap((s) => (s.latestThread?.authorId ? [s.latestThread.authorId] : [])))];
  const authors = useUsers(authorIds).data ?? [];
  const nameOf = (id: Id | null) => (id ? authors.find((u) => u.id === id)?.displayName ?? 'Someone' : 'Deleted account');
  return (
    <div className="mu-panel">
      <div className="mu-panel-scroll">
        <QueryState query={groups}>
          {(gs) => <QueryState query={channels}>
            {(cs) => <QueryState query={summaries}>
              {(ss) => {
                const board = buildBoard(gs, cs, ss);
                if (!board.length) return <StateMessage icon={<MessagesSquare size={20} aria-hidden />} title="No forums yet" body="Forum channels appear here, grouped by game group and category." />;
                return board.map((area) => (
                  <section key={area.id} aria-labelledby={`${area.id}-h`} style={{ padding: '8px 12px' }}>
                    <h2 id={`${area.id}-h`} style={{ fontSize: 15, margin: '8px 0' }}>{area.name}</h2>
                    {area.sections.map((section) => (
                      <section key={section.id} aria-labelledby={`${section.id}-h`} style={{ marginBottom: 12 }}>
                        <h3 id={`${section.id}-h`} className="mu-section-label" style={{ margin: '6px 0' }}>{section.name}</h3>
                        {section.forums.map(({ channel, summary }) => (
                          <article key={channel.id} aria-label={channel.name} style={{ display: 'grid', gridTemplateColumns: 'minmax(0, 1fr) auto', gap: 8, padding: '8px 10px', border: '1px solid var(--mu-line)', borderRadius: 6, marginBottom: 6 }}>
                            <div style={{ minWidth: 0 }}>
                              <button type="button" aria-label={`Open ${channel.name}`} onClick={() => openChannel(channel.id)} style={{ all: 'unset', cursor: 'pointer', fontWeight: 600 }}>{channel.name}</button>
                              {summary.archived && <span className="mu-badge" style={{ marginLeft: 6 }}>Archived</span>}
                              {channel.topic && <div style={{ fontSize: 12, color: 'var(--mu-text-2)' }}>{channel.topic}</div>}
                              <div style={{ fontSize: 12, color: 'var(--mu-text-3)' }}>{plural(summary.threadCount, 'thread')} · {plural(summary.postCount, 'post')}</div>
                            </div>
                            <div style={{ fontSize: 12, textAlign: 'right', maxWidth: 240 }}>
                              {summary.latestThread
                                ? <><div style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{summary.latestThread.title}</div>
                                  <div style={{ color: 'var(--mu-text-3)' }}>by {nameOf(summary.latestThread.authorId)} · {when(summary.latestThread.lastActivityAt)}</div></>
                                : <span style={{ color: 'var(--mu-text-3)' }}>No threads yet</span>}
                            </div>
                          </article>
                        ))}
                      </section>
                    ))}
                  </section>
                ));
              }}
            </QueryState>}
          </QueryState>}
        </QueryState>
      </div>
    </div>
  );
}

/** The board as a workspace panel: the community it was opened for, else the active one. */
export function ForumBoardPanel({ params }: IDockviewPanelProps<ModuleParams>) {
  const active = useUi((s) => s.activeCommunityId);
  const scope = params?.communityScope;
  const communityId = scope && scope !== 'all' ? scope : active;
  if (!communityId) return <StateMessage title="No community selected" body="Pick a community in the navigator." />;
  return <ForumBoard key={communityId} communityId={communityId} />;
}
