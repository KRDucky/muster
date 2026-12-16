import { useEffect, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { IDockviewPanelProps } from 'dockview-react';
import { ArrowDown, ArrowUp, CheckCheck, FolderPlus, MessagesSquare, Pencil, Plus, Settings2 } from 'lucide-react';
import type { Category, Channel, ForumSummary, GameGroup, Id } from '@/types/models';
import { Button, IconButton } from '@/components/ui/primitives';
import { CategorySettingsDialog, ChannelSettingsDialog, NewCategoryDialog, NewChannelDialog } from '@/features/communities/StructureDialogs';
import { services } from '@/services/container';
import { can } from '@/lib/permissions';
import { problemOf } from '@/lib/problem';
import { reorderPositions } from '@/lib/reorder';
import type { ModuleParams } from '@/types/workspace';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { useCapabilities, useChannels, useCommunities, useForumSummaries, useGroups, useMyPermissions, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { openChannel } from '@/features/workspaces/actions';
import { formatDateTime } from '@/lib/dates';

export interface BoardForum { channel: Channel; summary: ForumSummary }
export interface BoardSection { id: Id; name: string; forums: BoardForum[] }

const isLoose = (id: Id) => id.endsWith('#uncategorized');

/** The community-wide forums are the base group's (`<community>#community`); the server calls that area `null`. */
const isBase = (groupId: Id) => groupId.endsWith('#community');

/**
 * One area's forum board, as Guilded built one: the area is a game group (or the community-wide base group),
 * sections its categories ("Other forums" for forum channels outside one), sub-forums the forum channels.
 * Only forum channels in `channels` (those the member can view) are kept; empty sections go,
 * unless `keepEmpty` (while arranging the board, so a first sub-forum can be added to a new section).
 */
export function buildBoard(groups: GameGroup[], channels: Channel[], summaries: ForumSummary[], areaId: Id, keepEmpty = false): BoardSection[] {
  const area = groups.find((g) => g.id === areaId);
  if (!area) return [];
  const byId = new Map(channels.map((c) => [c.id, c]));
  const summaryOf = (c: Channel): ForumSummary => summaries.find((s) => s.channelId === c.id)
    ?? { channelId: c.id, archived: c.archived, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null, unread: false };
  return [...area.categories.filter((c) => !isLoose(c.id)), ...area.categories.filter((c) => isLoose(c.id))].map((cat) => ({
    id: cat.id,
    name: isLoose(cat.id) ? 'Other forums' : cat.name,
    forums: cat.channelIds.map((id) => byId.get(id)).filter((c): c is Channel => c?.type === 'forum').map((channel) => ({ channel, summary: summaryOf(channel) })),
  })).filter((s) => s.forums.length || (keepEmpty && !isLoose(s.id)));
}

/** What the board is called: "Forum" for the community-wide one, "GROUP · Forum" for a game group's. */
export const boardTitle = (groupId: Id, groups: GameGroup[] | undefined): string => {
  const group = isBase(groupId) ? undefined : groups?.find((g) => g.id === groupId);
  return group ? `${group.name} · Forum` : 'Forum';
};

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;
const when = formatDateTime;

type Dialog =
  | { kind: 'section' }
  | { kind: 'forum'; categoryId: Id | undefined }
  | { kind: 'edit-section'; category: Category }
  | { kind: 'edit-forum'; channel: Channel };

/** One area's forum board: its sections and sub-forums with their counts, latest topic and unread mark. */
export function ForumBoard({ communityId, groupId }: { communityId: Id; groupId: Id }) {
  const groups = useGroups(communityId);
  const channels = useChannels(communityId);
  const summaries = useForumSummaries(communityId);
  const qc = useQueryClient();
  const community = useCommunities().data?.find((c) => c.id === communityId);
  const caps = useCapabilities(community?.instanceId).data;
  const canManage = can(useMyPermissions(communityId).data, 'channels.manage');
  const [managing, setManaging] = useState(false);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const editing = canManage && managing;
  /** Runs moves one after another; the first refusal stops the rest. The board refetches either way. */
  const move = async (steps: (() => Promise<unknown>)[]) => {
    setBusy(true);
    setProblem(null);
    try { for (const step of steps) await step(); }
    catch (e) { setProblem(problemOf(e)); }
    finally {
      // Buttons stay off until the new order is on screen: a move worked out from the old order would undo this one.
      await Promise.all([['groups'], ['channels'], ['forumSummaries']].map((queryKey) => qc.invalidateQueries({ queryKey })));
      setBusy(false);
    }
  };
  /**
   * Moves item `id` to where `target` is among `ids` (a section's channels, or an area's categories, forum or not,
   * so their relative order holds). Every sibling the member can see gets its new index, so positions that tie still reorder.
   */
  const reorder = (ids: Id[], id: Id, target: Id, visible: (id: Id) => boolean, send: (id: Id, position: number) => Promise<unknown>) =>
    void move(reorderPositions(ids, ids.indexOf(id), ids.indexOf(target)).filter((e) => visible(e.id)).map((e) => () => send(e.id, e.position)));
  const moveButtons = (label: string, prev: Id | undefined, next: Id | undefined, go: (target: Id) => void) => <>
    {prev && <IconButton icon={ArrowUp} label={`Move ${label} up`} disabled={busy} onClick={() => go(prev)} />}
    {next && <IconButton icon={ArrowDown} label={`Move ${label} down`} disabled={busy} onClick={() => go(next)} />}
  </>;
  const newestId = summaries.data?.newestMemberId ?? null;
  const authorIds = [...new Set([...(summaries.data?.forums ?? []).flatMap((s) => (s.latestThread?.authorId ? [s.latestThread.authorId] : [])), ...(newestId ? [newestId] : [])])];
  const authors = useUsers(authorIds).data ?? [];
  const nameOf = (id: Id | null) => (id ? authors.find((u) => u.id === id)?.displayName ?? 'Someone' : 'Deleted account');
  const title = boardTitle(groupId, groups.data);
  const markAllRead = async () => {
    setProblem(null);
    try {
      await services().collaboration.markForumAreaRead(communityId, isBase(groupId) ? null : groupId);
      await Promise.all([['forumSummaries'], ['topics']].map((queryKey) => qc.invalidateQueries({ queryKey })));
    } catch (e) { setProblem(problemOf(e)); }
  };
  return (
    <div className="mu-panel mu-forum-board">
      <div style={{ display: 'flex', gap: 6, padding: 8, alignItems: 'center' }}>
        <h2 style={{ fontSize: 15, margin: 0, flex: 1 }}>{title}</h2>
        {editing && <Button icon={FolderPlus} variant="ghost" disabled={!community} onClick={() => setDialog({ kind: 'section' })}>New section</Button>}
        <Button icon={CheckCheck} variant="ghost" onClick={() => void markAllRead()}>Mark all read</Button>
        {canManage && <Button icon={Settings2} variant={managing ? 'primary' : undefined} aria-pressed={managing} onClick={() => setManaging(!managing)}>Manage forums</Button>}
      </div>
      {problem && <div role="alert" className="mu-problem" style={{ margin: '0 8px' }}>{problem}</div>}
      <div className="mu-panel-scroll">
        <QueryState query={groups}>
          {(gs) => <QueryState query={channels}>
            {(cs) => <QueryState query={summaries}>
              {(ss) => {
                const board = buildBoard(gs, cs, ss.forums, groupId, editing);
                const visible = new Set(cs.map((c) => c.id));
                if (!board.length) return <StateMessage icon={<MessagesSquare size={20} aria-hidden />} title="No forums yet" body="Forum channels in this group appear here, by category." />;
                const categories = (gs.find((g) => g.id === groupId)?.categories ?? []).filter((c) => !isLoose(c.id));
                const shownSections = board.filter((x) => !isLoose(x.id));
                const forums = board.flatMap((x) => x.forums);
                const topics = forums.reduce((n, f) => n + f.summary.threadCount, 0);
                const posts = forums.reduce((n, f) => n + f.summary.postCount, 0);
                return <div style={{ padding: '0 12px 12px' }}>
                  {board.map((section) => {
                    const loose = isLoose(section.id);
                    const category = categories.find((c) => c.id === section.id);
                    const at = shownSections.findIndex((x) => x.id === section.id);
                    const sectionIds = gs.find((g) => g.id === groupId)?.categories.find((c) => c.id === section.id)?.channelIds ?? [];
                    return (
                    <section key={section.id} aria-labelledby={`${section.id}-h`} className="mu-forum-section">
                      <div className="mu-forum-bar">
                        <h3 id={`${section.id}-h`}>{section.name}</h3>
                        <span className="mu-forum-col" aria-hidden>Topics</span>
                        <span className="mu-forum-col" aria-hidden>Posts</span>
                        <span className="mu-forum-col mu-forum-col-last" aria-hidden>Last post</span>
                        {editing && <span className="mu-forum-tools">
                          {!loose && moveButtons(section.name, shownSections[at - 1]?.id, shownSections[at + 1]?.id,
                            (target) => reorder(categories.map((c) => c.id), section.id, target, () => true, (id, position) => services().communities.moveCategory(communityId, id, position)))}
                          {category && <IconButton icon={Settings2} label={`Edit ${section.name}`} onClick={() => setDialog({ kind: 'edit-section', category })} />}
                          <IconButton icon={Plus} label={`New sub-forum in ${section.name}`} disabled={!community} onClick={() => setDialog({ kind: 'forum', categoryId: loose ? undefined : section.id })} />
                        </span>}
                      </div>
                      {!section.forums.length && <div className="mu-forum-card" style={{ color: 'var(--mu-text-3)', fontSize: 12 }}>No forums in this section yet</div>}
                      {section.forums.map(({ channel, summary }, fi) => (
                        <article key={channel.id} aria-label={channel.name} className="mu-forum-card">
                          <div className="mu-forum-name">
                            <span className="mu-forum-icon" data-unread={summary.unread || undefined}><MessagesSquare size={14} aria-hidden /></span>
                            <div style={{ minWidth: 0 }}>
                              {summary.unread && <span className="mu-unread-dot"><span className="mu-sr-only">New posts</span></span>}
                              <button type="button" aria-label={`Open ${channel.name}`} onClick={() => openChannel(channel.id)} style={{ all: 'unset', cursor: 'pointer', fontWeight: 600 }}>{channel.name}</button>
                              {channel.archived && <span className="mu-badge" style={{ marginLeft: 6 }}>Archived</span>}
                              {editing && <span style={{ marginLeft: 6, display: 'inline-flex', gap: 2, verticalAlign: 'middle' }}>
                                {moveButtons(channel.name, section.forums[fi - 1]?.channel.id, section.forums[fi + 1]?.channel.id,
                                  (target) => reorder(sectionIds, channel.id, target, (id) => visible.has(id), (id, position) => services().communities.updateChannel(communityId, id, { position })))}
                                <IconButton icon={Pencil} label={`Edit ${channel.name}`} onClick={() => setDialog({ kind: 'edit-forum', channel })} />
                              </span>}
                              {channel.topic && <div style={{ fontSize: 12, color: 'var(--mu-text-3)' }}>{channel.topic}</div>}
                            </div>
                          </div>
                          <span className="mu-forum-n">{summary.threadCount}<span className="mu-forum-unit"> {summary.threadCount === 1 ? 'topic' : 'topics'}</span></span>
                          <span className="mu-forum-n">{summary.postCount}<span className="mu-forum-unit"> {summary.postCount === 1 ? 'post' : 'posts'}</span></span>
                          <div className="mu-forum-last">
                            {summary.latestThread
                              ? <><div style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', color: 'var(--mu-accent)' }}>{summary.latestThread.title}</div>
                                <div style={{ color: 'var(--mu-text-3)' }}>{nameOf(summary.latestThread.authorId)} · {when(summary.latestThread.lastActivityAt)}</div></>
                              : <span style={{ color: 'var(--mu-text-3)' }}>No topics yet</span>}
                          </div>
                        </article>
                      ))}
                    </section>
                    ); })}
                  <footer className="mu-forum-foot">
                    {plural(topics, 'topic')} · {plural(posts, 'post')}{newestId && <> · Newest member: <span style={{ color: 'var(--mu-accent)' }}>{nameOf(newestId)}</span></>}
                  </footer>
                </div>;
              }}
            </QueryState>}
          </QueryState>}
        </QueryState>
      </div>
      {dialog?.kind === 'section' && community && <NewCategoryDialog community={community} groups={groups.data ?? []} initialGroupId={groupId} open onOpenChange={(o) => { if (!o) setDialog(null); }} />}
      {dialog?.kind === 'forum' && community && <NewChannelDialog community={community} groups={groups.data ?? []} caps={caps} initial={{ type: 'forum', groupId, categoryId: dialog.categoryId }} open onOpenChange={(o) => { if (!o) setDialog(null); }} />}
      {dialog?.kind === 'edit-section' && <CategorySettingsDialog communityId={communityId} category={dialog.category} open onOpenChange={(o) => { if (!o) setDialog(null); }} />}
      {dialog?.kind === 'edit-forum' && <ChannelSettingsDialog communityId={communityId} channel={dialog.channel} groups={groups.data ?? []} open onOpenChange={(o) => { if (!o) setDialog(null); }} />}
    </div>
  );
}

/** The board as a workspace panel: the community and group it was opened for (else the active community's community-wide board). */
export function ForumBoardPanel({ params, api }: IDockviewPanelProps<ModuleParams>) {
  const active = useUi((s) => s.activeCommunityId);
  const scope = params?.communityScope;
  const communityId = scope && scope !== 'all' ? scope : active;
  const groupId = params?.groupScope ?? (communityId ? `${communityId}#community` : '');
  const title = boardTitle(groupId, useGroups(communityId).data);
  useEffect(() => { api?.setTitle(title); }, [api, title]);
  if (!communityId) return <StateMessage title="No community selected" body="Pick a community in the navigator." />;
  return <ForumBoard key={`${communityId} ${groupId}`} communityId={communityId} groupId={groupId} />;
}
