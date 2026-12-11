import { useState } from 'react';
import { ChevronDown, ChevronRight, LogIn, Plus, UserPlus } from 'lucide-react';
import { CreateCommunityDialog, InviteDialog, JoinCommunityDialog } from './CommunityDialogs';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';
import { qk, useCapabilities, useChannels, useCommunities, useGroups, useInstances } from '@/hooks/queries';
import { LeftOutNotice } from '@/components/ui/LeftOutNotice';
import { isChannelAvailable } from '@/types/capabilities';
import { ServerGate } from '@/components/ui/ServerGates';
import { useUi } from '@/stores/uiStore';
import { useWorkspaces } from '@/stores/workspaceStore';
import { Avatar, Button, Chip, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { CHANNEL_TYPE_META } from '@/features/channels/channelTypes';
import { openChannel } from '@/features/workspaces/actions';

/** Communities grouped by the server that hosts them. Each server has its own account and state. */
export function CommunitiesPanel() {
  const communities = useCommunities();
  const instances = useInstances().data ?? [];
  const active = useUi((s) => s.activeCommunityId);
  const select = (id: string) => {
    useUi.getState().set({ activeCommunityId: id });
    const assigned = useWorkspaces.getState().workspaceForCommunity(id);
    if (assigned) useWorkspaces.getState().activate(assigned.id);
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
  const serverId = communities.find((c) => c.id === active)?.instanceId;
  const caps = useCapabilities(serverId).data;
  // Channels of disabled server modules disappear from navigation.
  const channels = (useChannels(active).data ?? []).filter((c) => isChannelAvailable(caps, c.type));
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [q, setQ] = useState('');
  return (
    <div className="mu-panel">
      <div style={{ padding: 8, display: 'grid', gap: 6 }}>
        <input className="mu-input" aria-label="Filter channels" placeholder="Filter channels" value={q} onChange={(e) => setQ(e.target.value)} />
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }}>{communities.map((c) => <Chip key={c.id} pressed={c.id === active} onClick={() => useUi.getState().set({ activeCommunityId: c.id })}>{c.name}</Chip>)}</div>
      </div>
      <div className="mu-panel-scroll">
        <ServerGate serverId={serverId}>
        <QueryState query={groups}>
          {(gs) => <>{gs.map((g) => {
            const isOpen = q !== '' || (open[g.id] ?? true);
            return (
              <div key={g.id}>
                <Row onClick={() => setOpen({ ...open, [g.id]: !isOpen })} leading={isOpen ? <ChevronDown size={16} aria-hidden /> : <ChevronRight size={16} aria-hidden />} title={g.name} sub={g.game ? `Game group · ${g.game}` : 'Community-wide'} />
                {isOpen && g.categories.map((cat) => (
                  <div key={cat.id}>
                    <div className="mu-section-label" style={{ paddingLeft: 30 }}>{cat.name}</div>
                    {cat.channelIds.map((id) => channels.find((c) => c.id === id)).filter((c) => c && c.name.includes(q)).map((c) => { const M = CHANNEL_TYPE_META[c!.type]; return (
                      <Row key={c!.id} indent={20} onClick={() => openChannel(c!.id)} leading={<M.icon size={16} aria-label={M.label} />} title={c!.name} trailing={c!.mentionCount ? <span className="mu-badge" data-tone="accent">@</span> : c!.unreadCount ? <span className="mu-badge">{c!.unreadCount}</span> : null} />
                    ); })}
                  </div>
                ))}
              </div>
            );
          })}</>}
        </QueryState>
        </ServerGate>
      </div>
    </div>
  );
}
