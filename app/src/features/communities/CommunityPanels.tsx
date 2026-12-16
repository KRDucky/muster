import { useEffect, useRef, useState } from 'react';
import { LayoutList, Settings } from 'lucide-react';
import { ChannelRow } from './ChannelRow';
import { CommunityMenu } from './CommunityMenu';
import { canManageStructure, CategorySettingsDialog, ChannelSettingsDialog, GroupSettingsDialog, StructureMenu } from './StructureDialogs';
import type { Category, Channel, GameGroup, Id } from '@/types/models';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';
import { useCapabilities, useChannels, useCommunities, useForumSummaries, useGroups } from '@/hooks/queries';
import { isChannelAvailable } from '@/types/capabilities';
import { ServerGate } from '@/components/ui/ServerGates';
import { originOf } from '@/services/http/scopedId';
import { useUi } from '@/stores/uiStore';
import { IconButton, Row } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { openForumBoard } from '@/features/workspaces/actions';
import { useNarrow } from '@/features/workspaces/narrow';
import { useShell } from '@/stores/shellStore';
import { useSettings } from '@/stores/settingsStore';
import { GroupPicker, GroupStrip } from './GroupStrip';
import { groupLabel, groupOfChannel, selectedGroup } from './groups';

/** Groups → categories → channels for one community. Collapsible; not a permanent sidebar. */
export function NavigatorPanel(_props: IDockviewPanelProps<ModuleParams>) {
  const communities = useCommunities().data ?? [];
  const active = useUi((s) => s.activeCommunityId);
  const groups = useGroups(active);
  const community = communities.find((c) => c.id === active);
  const serverId = originOf(active) ?? community?.instanceId;
  const owner = canManageStructure(community);
  const [editing, setEditing] = useState<{ channel: Channel } | { category: Category } | { group: GameGroup } | null>(null);
  const closeEditing = (o: boolean) => { if (!o) setEditing(null); };
  const caps = useCapabilities(serverId).data;
  // Channels of disabled server modules disappear from navigation.
  const channels = (useChannels(active).data ?? []).filter((c) => isChannelAvailable(caps, c.type));
  const [q, setQ] = useState('');
  const narrow = useNarrow();
  const muted = useSettings((s) => s.mutedChannels);
  const all = groups.data ?? [];
  // One group at a time (Guilded's strip); the base group only, until a game group exists.
  const remembered = useShell((s) => s.lastGroup[active]);
  const selected = selectedGroup(all, remembered);
  // A remembered group the list lacks may be new (a channel in it was just opened): ask once more, then forget it.
  const askedAgain = useRef<Id | null>(null);
  const { data: listed, isSuccess: loaded, isFetching: asking, refetch, dataUpdatedAt: answeredAt } = groups;
  useEffect(() => {
    if (!loaded || asking || !remembered) return;
    if (listed?.some((g) => g.id === remembered)) { askedAgain.current = null; return; }
    if (askedAgain.current === remembered) { useShell.getState().forgetGroup(active); return; }
    askedAgain.current = remembered;
    void refetch();
    // answeredAt: a second answer equal to the first still counts as asked.
  }, [listed, loaded, asking, refetch, answeredAt, remembered, active]);
  const select = (id: string) => useShell.getState().rememberGroup(active, id);
  const strip = all.length > 1;
  // Forums live on each group's board (one "Forum" entry), not as rows of their own.
  const forums = channels.filter((c) => c.type === 'forum');
  const rowChannels = channels.filter((c) => c.type !== 'forum');
  const board = useForumSummaries(forums.length ? active : null).data;
  const forumEntry = (g: GameGroup) => {
    const mine = forums.filter((c) => groupOfChannel(c) === g.id);
    if (!mine.length) return null;
    const unread = board?.forums.some((f) => f.unread && mine.some((c) => c.id === f.channelId));
    return <Row onClick={() => openForumBoard(active, g.id)} leading={<LayoutList size={16} aria-hidden />} title="Forum"
      meta={unread ? <span className="mu-unread-dot"><span className="mu-sr-only">New posts</span></span> : undefined} />;
  };
  const settingsFor = (g: GameGroup) => owner && !g.id.endsWith('#community')
    ? <span className="mu-row-actions"><IconButton icon={Settings} label={`Group settings for ${g.name}`} onClick={() => setEditing({ group: g })} /></span> : null;
  return (
    <div className="mu-panel mu-navigator">
      {strip && !narrow && community && <GroupStrip community={community} groups={all} channels={channels} muted={muted} selectedId={selected?.id} onSelect={select} canAdd={owner} />}
      <div className="mu-panel">
      <div style={{ padding: 8, display: 'grid', gap: 6 }}>
        {community && <CommunityMenu community={community} />}
        {strip && narrow && <GroupPicker groups={all} channels={channels} muted={muted} selectedId={selected?.id} onSelect={select} />}
        <div style={{ display: 'flex', gap: 4, alignItems: 'center' }}>
          <input className="mu-input" style={{ flex: 1 }} aria-label="Filter channels" placeholder="Filter channels" value={q} onChange={(e) => setQ(e.target.value)} />
          {owner && <StructureMenu community={community} groups={groups.data ?? []} caps={caps} />}
        </div>
      </div>
      <div className="mu-panel-scroll">
        <ServerGate serverId={serverId}>
        <QueryState query={groups}>
          {(gs) => <>{(q ? gs : gs.filter((g) => g.id === selected?.id)).map((g) => {
            // Searching lists every group under its heading; otherwise only the selected group, with its settings for owners.
            const heading = q || settingsFor(g);
            return (
              <div key={g.id}>
                {heading && <Row title={groupLabel(g, gs.indexOf(g))} sub={gs.indexOf(g) === 0 ? 'Community-wide' : g.game ? `Game group · ${g.game}` : 'Game group'} trailing={settingsFor(g)} />}
                {!q && forumEntry(g)}
                {g.categories.filter((cat) => !cat.channelIds.length || cat.channelIds.some((id) => !forums.some((c) => c.id === id))).map((cat) => (
                  <div key={cat.id}>
                    <div className="mu-section-label mu-category" style={{ paddingLeft: 30 }}><span style={{ flex: 1 }}>{cat.name}</span>{owner && !cat.id.endsWith('#uncategorized') && <span className="mu-row-actions"><IconButton icon={Settings} label={`Category settings for ${cat.name}`} onClick={() => setEditing({ category: cat })} /></span>}</div>
                    {cat.channelIds.map((id) => rowChannels.find((c) => c.id === id)).filter((c): c is Channel => !!c && c.name.includes(q)).map((c) => (
                      <ChannelRow key={c.id} communityId={active} channel={c} manage={owner} onSettings={() => setEditing({ channel: c })} />
                    ))}
                  </div>
                ))}
              </div>
            );
          })}</>}
        </QueryState>
        </ServerGate>
      </div>
      </div>
      {editing && 'channel' in editing && <ChannelSettingsDialog key={editing.channel.id} communityId={active} channel={editing.channel} groups={groups.data ?? []} communityQuality={community?.voiceQuality} open onOpenChange={closeEditing} />}
      {editing && 'category' in editing && <CategorySettingsDialog key={editing.category.id} communityId={active} category={editing.category} open onOpenChange={closeEditing} />}
      {editing && 'group' in editing && <GroupSettingsDialog key={editing.group.id} communityId={active} group={editing.group} open onOpenChange={closeEditing} />}
    </div>
  );
}
