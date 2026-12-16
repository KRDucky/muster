import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { IDockviewPanelProps } from 'dockview-react';
import { ArrowDown, ArrowUp, FolderPlus, MessagesSquare, Pencil, Plus, Settings2 } from 'lucide-react';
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
export interface BoardArea { id: Id; name: string; sections: BoardSection[] }

const isLoose = (id: Id) => id.endsWith('#uncategorized');

/**
 * The forum board, as Guilded built one: areas are the community's groups (and its community-wide part),
 * sections their categories ("Other forums" for forum channels outside one), sub-forums the forum channels.
 * Only forum channels in `channels` (those the member can view) are kept; empty sections and areas go,
 * unless `keepEmpty` (while arranging the board, so a first sub-forum can be added to a new section).
 */
export function buildBoard(groups: GameGroup[], channels: Channel[], summaries: ForumSummary[], keepEmpty = false): BoardArea[] {
  const byId = new Map(channels.map((c) => [c.id, c]));
  const summaryOf = (c: Channel): ForumSummary => summaries.find((s) => s.channelId === c.id)
    ?? { channelId: c.id, archived: c.archived, threadCount: 0, postCount: 0, lastActivityAt: null, latestThread: null, unread: false };
  return groups.map((g) => {
    const sections = [...g.categories.filter((c) => !isLoose(c.id)), ...g.categories.filter((c) => isLoose(c.id))].map((cat) => ({
      id: cat.id,
      name: isLoose(cat.id) ? 'Other forums' : cat.name,
      forums: cat.channelIds.map((id) => byId.get(id)).filter((c): c is Channel => c?.type === 'forum').map((channel) => ({ channel, summary: summaryOf(channel) })),
    })).filter((s) => s.forums.length || (keepEmpty && !isLoose(s.id)));
    return { id: g.id, name: g.name, sections };
  }).filter((a) => a.sections.length || keepEmpty);
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;
const when = formatDateTime;

type Dialog =
  | { kind: 'section'; groupId: Id }
  | { kind: 'forum'; groupId: Id; categoryId: Id | undefined }
  | { kind: 'edit-section'; category: Category }
  | { kind: 'edit-forum'; channel: Channel };

/** A community's forums board: areas, sections and sub-forums with their counts and latest thread. */
export function ForumBoard({ communityId }: { communityId: Id }) {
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
  const authorIds = [...new Set((summaries.data?.forums ?? []).flatMap((s) => (s.latestThread?.authorId ? [s.latestThread.authorId] : [])))];
  const authors = useUsers(authorIds).data ?? [];
  const nameOf = (id: Id | null) => (id ? authors.find((u) => u.id === id)?.displayName ?? 'Someone' : 'Deleted account');
  return (
    <div className="mu-panel">
      {canManage && <div style={{ display: 'flex', gap: 6, padding: 8, alignItems: 'center' }}>
        <span style={{ flex: 1 }} />
        <Button icon={Settings2} variant={managing ? 'primary' : undefined} aria-pressed={managing} onClick={() => setManaging(!managing)}>Manage forums</Button>
      </div>}
      {problem && <div role="alert" className="mu-problem" style={{ margin: '0 8px' }}>{problem}</div>}
      <div className="mu-panel-scroll">
        <QueryState query={groups}>
          {(gs) => <QueryState query={channels}>
            {(cs) => <QueryState query={summaries}>
              {(ss) => {
                const board = buildBoard(gs, cs, ss.forums, editing);
                const allGroups = gs;
                const visible = new Set(cs.map((c) => c.id));
                if (!board.length) return <StateMessage icon={<MessagesSquare size={20} aria-hidden />} title="No forums yet" body="Forum channels appear here, grouped by game group and category." />;
                return board.map((area) => (
                  <section key={area.id} aria-labelledby={`${area.id}-h`} style={{ padding: '8px 12px' }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                      <h2 id={`${area.id}-h`} style={{ fontSize: 15, margin: '8px 0', flex: 1 }}>{area.name}</h2>
                      {editing && <Button icon={FolderPlus} variant="ghost" aria-label={`New section in ${area.name}`} disabled={!community} onClick={() => setDialog({ kind: 'section', groupId: area.id })}>New section</Button>}
                    </div>
                    {area.sections.map((section) => {
                      const loose = isLoose(section.id);
                      const categories = (allGroups.find((g) => g.id === area.id)?.categories ?? []).filter((c) => !isLoose(c.id));
                      const category = categories.find((c) => c.id === section.id);
                      const shownSections = area.sections.filter((x) => !isLoose(x.id));
                      const at = shownSections.findIndex((x) => x.id === section.id);
                      const sectionIds = allGroups.find((g) => g.id === area.id)?.categories.find((c) => c.id === section.id)?.channelIds ?? [];
                      return (
                      <section key={section.id} aria-labelledby={`${section.id}-h`} style={{ marginBottom: 12 }}>
                        <div style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
                          <h3 id={`${section.id}-h`} className="mu-section-label" style={{ margin: '6px 0', flex: 1 }}>{section.name}</h3>
                          {editing && <>
                            {!loose && moveButtons(section.name, shownSections[at - 1]?.id, shownSections[at + 1]?.id,
                              (target) => reorder(categories.map((c) => c.id), section.id, target, () => true, (id, position) => services().communities.moveCategory(communityId, id, position)))}
                            {category && <IconButton icon={Settings2} label={`Edit ${section.name}`} onClick={() => setDialog({ kind: 'edit-section', category })} />}
                            <IconButton icon={Plus} label={`New sub-forum in ${section.name}`} disabled={!community} onClick={() => setDialog({ kind: 'forum', groupId: area.id, categoryId: loose ? undefined : section.id })} />
                          </>}
                        </div>
                        {!section.forums.length && <div style={{ fontSize: 12, color: 'var(--mu-text-3)', padding: '2px 10px 6px' }}>No forums in this section yet</div>}
                        {section.forums.map(({ channel, summary }, fi) => (
                          <article key={channel.id} aria-label={channel.name} style={{ display: 'grid', gridTemplateColumns: 'minmax(0, 1fr) auto', gap: 8, padding: '8px 10px', border: '1px solid var(--mu-line)', borderRadius: 6, marginBottom: 6 }}>
                            <div style={{ minWidth: 0 }}>
                              <button type="button" aria-label={`Open ${channel.name}`} onClick={() => openChannel(channel.id)} style={{ all: 'unset', cursor: 'pointer', fontWeight: 600 }}>{channel.name}</button>
                              {channel.archived && <span className="mu-badge" style={{ marginLeft: 6 }}>Archived</span>}
                              {editing && <span style={{ marginLeft: 6, display: 'inline-flex', gap: 2, verticalAlign: 'middle' }}>
                                {moveButtons(channel.name, section.forums[fi - 1]?.channel.id, section.forums[fi + 1]?.channel.id,
                                  (target) => reorder(sectionIds, channel.id, target, (id) => visible.has(id), (id, position) => services().communities.updateChannel(communityId, id, { position })))}
                                <IconButton icon={Pencil} label={`Edit ${channel.name}`} onClick={() => setDialog({ kind: 'edit-forum', channel })} />
                              </span>}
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
                      ); })}
                  </section>
                ));
              }}
            </QueryState>}
          </QueryState>}
        </QueryState>
      </div>
      {dialog?.kind === 'section' && community && <NewCategoryDialog community={community} groups={groups.data ?? []} initialGroupId={dialog.groupId} open onOpenChange={(o) => { if (!o) setDialog(null); }} />}
      {dialog?.kind === 'forum' && community && <NewChannelDialog community={community} groups={groups.data ?? []} caps={caps} initial={{ type: 'forum', groupId: dialog.groupId, categoryId: dialog.categoryId }} open onOpenChange={(o) => { if (!o) setDialog(null); }} />}
      {dialog?.kind === 'edit-section' && <CategorySettingsDialog communityId={communityId} category={dialog.category} open onOpenChange={(o) => { if (!o) setDialog(null); }} />}
      {dialog?.kind === 'edit-forum' && <ChannelSettingsDialog communityId={communityId} channel={dialog.channel} groups={groups.data ?? []} open onOpenChange={(o) => { if (!o) setDialog(null); }} />}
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
