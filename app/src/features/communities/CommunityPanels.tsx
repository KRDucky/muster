import { useState } from 'react';
import { LayoutList, LogIn, Plus, Settings, UserPlus } from 'lucide-react';
import { ChannelRow } from './ChannelRow';
import { CreateCommunityDialog, InviteDialog, JoinCommunityDialog } from './CommunityDialogs';
import { CommunityMenu } from './CommunityMenu';
import { canManageStructure, CategorySettingsDialog, ChannelSettingsDialog, GroupSettingsDialog, StructureMenu } from './StructureDialogs';
import type { Category, Channel, GameGroup } from '@/types/models';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';
import { qk, useCapabilities, useChannels, useCommunities, useGroups, useInstances } from '@/hooks/queries';
import { LeftOutNotice } from '@/components/ui/LeftOutNotice';
import { isChannelAvailable } from '@/types/capabilities';
import { ServerGate } from '@/components/ui/ServerGates';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { openForumBoard } from '@/features/workspaces/actions';
import { useNarrow } from '@/features/workspaces/narrow';
import { useShell } from '@/stores/shellStore';
import { useSettings } from '@/stores/settingsStore';
import { GroupPicker, GroupStrip } from './GroupStrip';
import { selectedGroup } from './groups';

/** Communities grouped by the server that hosts them. Each server has its own account and state. */
export function CommunitiesPanel() {
  const communities = useCommunities();
  const instances = useInstances().data ?? [];
  const active = useUi((s) => s.activeCommunityId);
  const select = (id: string) => {
    useUi.getState().set({ activeCommunityId: id });
  };
  const [dialog, setDialog] = useState<'create' | 'join' | 'invite' | null>(null);
  const close = (open: boolean) => { if (!open) setDialog(null); };
  return (
    <div className="mu-panel mu-panel-scroll">
      <div style={{ display: 'flex', gap: 6, padding: 8, flexWrap: 'wrap' }}>
        <Button icon={Plus} onClick={() => setDialog('create')}>Create community</Button>
        <Button icon={LogIn} onClick={() => setDialog('join')}>Join with invite</Button>
        {(communities.data ?? []).some((c) => c.id === active) && <Button icon={UserPlus} onClick={() => setDialog('invite')}>Invite people</Button>}
      </div>
      <CreateCommunityDialog open={dialog === 'create'} onOpenChange={close} />
      <JoinCommunityDialog open={dialog === 'join'} onOpenChange={close} />
      {active && <InviteDialog key={active} communityId={active} open={dialog === 'invite'} onOpenChange={close} />}
      <LeftOutNotice list="communities" queryKey={qk.communities} />
      <QueryState query={communities}>
        {(list) => <>{instances.filter((i) => list.some((c) => c.instanceId === i.id)).map((inst) => (
          <Section key={inst.id} label={inst.host} note={inst.latencyMs !== null ? `${inst.latencyMs} ms` : undefined}>
            {list.filter((c) => c.instanceId === inst.id).map((c) => <Row key={c.id} selected={c.id === active} onClick={() => select(c.id)} leading={<Avatar name={c.name} />} title={c.name} sub={[c.onlineCount !== null ? `${c.onlineCount} online` : null, `${c.memberCount.toLocaleString()} members`, c.myRole].filter(Boolean).join(' · ')} />)}
          </Section>
        ))}</>}
      </QueryState>
    </div>
  );
}

/** Groups → categories → channels for one community. Collapsible; not a permanent sidebar. */
export function NavigatorPanel(_props: IDockviewPanelProps<ModuleParams>) {
  const communities = useCommunities().data ?? [];
  const active = useUi((s) => s.activeCommunityId);
  const groups = useGroups(active);
  const community = communities.find((c) => c.id === active);
  const serverId = community?.instanceId;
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
  const selected = selectedGroup(all, useShell((s) => s.lastGroup[active]));
  const select = (id: string) => useShell.getState().rememberGroup(active, id);
  const strip = all.length > 1;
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
        {channels.some((c) => c.type === 'forum') && !q && <Row onClick={() => openForumBoard(active)} leading={<LayoutList size={16} aria-hidden />} title="Forums" sub="Every forum, by group and category" />}
        <QueryState query={groups}>
          {(gs) => <>{(q ? gs : gs.filter((g) => g.id === selected?.id)).map((g) => {
            // Searching lists every group under its heading; otherwise only the selected group, with its settings for owners.
            const heading = q || settingsFor(g);
            return (
              <div key={g.id}>
                {heading && <Row title={g.name} sub={g.game ? `Game group · ${g.game}` : 'Community-wide'} trailing={settingsFor(g)} />}
                {g.categories.map((cat) => (
                  <div key={cat.id}>
                    <div className="mu-section-label mu-category" style={{ paddingLeft: 30 }}><span style={{ flex: 1 }}>{cat.name}</span>{owner && !cat.id.endsWith('#uncategorized') && <span className="mu-row-actions"><IconButton icon={Settings} label={`Category settings for ${cat.name}`} onClick={() => setEditing({ category: cat })} /></span>}</div>
                    {cat.channelIds.map((id) => channels.find((c) => c.id === id)).filter((c): c is Channel => !!c && c.name.includes(q)).map((c) => (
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
      {editing && 'channel' in editing && <ChannelSettingsDialog key={editing.channel.id} communityId={active} channel={editing.channel} groups={groups.data ?? []} open onOpenChange={closeEditing} />}
      {editing && 'category' in editing && <CategorySettingsDialog key={editing.category.id} communityId={active} category={editing.category} open onOpenChange={closeEditing} />}
      {editing && 'group' in editing && <GroupSettingsDialog key={editing.group.id} communityId={active} group={editing.group} open onOpenChange={closeEditing} />}
    </div>
  );
}
