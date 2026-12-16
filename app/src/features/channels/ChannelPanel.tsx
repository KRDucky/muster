import type { IDockviewPanelProps } from 'dockview-react';
import { ChevronRight } from 'lucide-react';
import type { ReactNode } from 'react';
import type { Channel } from '@/types/models';
import type { ModuleParams } from '@/types/workspace';
import { useChannel, useCommunities, useGroups, useInstances } from '@/hooks/queries';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { ChatView } from '@/features/messaging/ChatView';
import { VoiceChannelView } from '@/features/voice/VoicePanels';
import { StreamPlayerPanel } from '@/features/streaming/StreamingPanels';
import { CalendarPanel, AvailabilityPanel } from '@/features/calendar/CalendarPanels';
import { DocumentChannelView } from '@/features/documents/DocumentPanels';
import { BlogView } from '@/features/documents/BlogView';
import { PageView } from './PageView';
import { AnnouncementView, MediaView, PollView, TaskListView } from './ChannelViews';
import { TopicList } from '@/features/forums/TopicList';
import { FormView } from './FormViews';
import { CHANNEL_TYPE_META } from './channelTypes';
import { CHANNEL_MODULE } from '@/types/capabilities';
import { ServerGate } from '@/components/ui/ServerGates';
import { originOf } from '@/services/http/scopedId';

/** Instance › Community › Group › Category breadcrumb; segments open the navigator. */
function Breadcrumbs({ channel }: { channel: Channel }) {
  const communities = useCommunities().data ?? [];
  const instances = useInstances().data ?? [];
  const groups = useGroups(channel.communityId ?? '').data ?? [];
  if (!channel.communityId) return <nav aria-label="Breadcrumb" className="mu-crumbs">Direct messages</nav>;
  const c = communities.find((x) => x.id === channel.communityId);
  const g = groups.find((x) => x.id === channel.groupId);
  const cat = g?.categories.find((x) => x.id === channel.categoryId);
  const parts = [instances.find((i) => i.id === c?.instanceId)?.host, c?.name, g?.name, cat?.name].filter(Boolean) as string[];
  return <nav aria-label="Breadcrumb" className="mu-crumbs">{parts.map((p, i) => <span key={p} style={{ display: 'inline-flex', alignItems: 'center' }}>{i > 0 && <ChevronRight size={12} aria-hidden />}<span className={i === 0 ? 'mu-mono' : undefined}>{p}</span></span>)}</nav>;
}

/** One channel's view. Keyed by channel: switching channel in place starts fresh (no files, open thread or draft state carried over). */
export function ChannelBody({ channel, panel }: { channel: Channel; panel: IDockviewPanelProps<ModuleParams> }) {
  if (channel.archived) return <StateMessage title={`#${channel.name} is archived`} body="Moderators can restore it from Administration › Channels." />;
  switch (channel.type) {
    case 'text': case 'dm': case 'group-dm': return <ChatView key={channel.id} channel={channel} />;
    case 'announcement': return <AnnouncementView key={channel.id} channel={channel} />;
    case 'forum': return <TopicList key={channel.id} channel={channel} />;
    case 'voice': return <VoiceChannelView channel={channel} />;
    case 'stream': return <StreamPlayerPanel {...panel} />;
    case 'welcome': case 'rules': return <PageView channel={channel} />;
    case 'blog': return <BlogView key={channel.id} channel={channel} />;
    case 'calendar': return <CalendarPanel key={channel.id} {...panel} channel={channel} />;
    case 'scheduling': return <AvailabilityPanel key={channel.id} channel={channel} />;
    case 'application': case 'form': return <FormView key={channel.id} channel={channel} />;
    case 'poll': return <PollView key={channel.id} channel={channel} />;
    case 'media': return <MediaView key={channel.id} channel={channel} />;
    case 'list': return <TaskListView key={channel.id} channelId={channel.id} communityId={channel.communityId ?? undefined} />;
    case 'documents': return <DocumentChannelView key={channel.id} channel={channel} />;
    case 'net': return <StateMessage title={`#${channel.name} is a radio net`} body="Nobody joins a net: from a voice channel you monitor it to hear it, and transmit on it to be heard. Net controls arrive with the voice client." />;
  }
}

/**
 * Per-server sign-in state and module capability decide whether the channel body renders. The server comes from
 * the channel's own tagged id (DMs too): the community list drops a signed-out server, which would open the gate.
 */
export function ChannelServerGate({ channel, children }: { channel: Channel; children: ReactNode }) {
  const listed = useCommunities().data?.find((c) => c.id === channel.communityId)?.instanceId;
  return <ServerGate serverId={originOf(channel.id) ?? (channel.communityId ? listed : undefined)} module={CHANNEL_MODULE[channel.type]}>{children}</ServerGate>;
}

/** The single "channel" module. Any channel type, any number of instances. */
export function ChannelPanel(props: IDockviewPanelProps<ModuleParams>) {
  const query = useChannel(props.params.channelId);
  if (!props.params.channelId) return <StateMessage title="No channel selected" body="Pick a channel in the Navigator or with Ctrl+K." />;
  return (
    <QueryState query={query}>
      {(channel) => {
        const meta = CHANNEL_TYPE_META[channel.type];
        return (
          <div className="mu-panel">
            <header style={{ display: 'flex', alignItems: 'center', gap: 10, padding: '6px 10px 6px 12px', borderBottom: '1px solid var(--mu-line)' }}>
              <div style={{ flex: 1, minWidth: 0 }}>
                <Breadcrumbs channel={channel} />
                <h2 style={{ margin: 0, display: 'flex', alignItems: 'center', gap: 7, fontSize: 14 }}><meta.icon size={17} aria-hidden />{channel.name}<span className="mu-tag" style={{ color: 'var(--mu-text-2)', fontWeight: 400 }}>{meta.label}</span><span style={{ fontWeight: 400, fontSize: 12, color: 'var(--mu-text-3)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{channel.topic}</span></h2>
              </div>
            </header>
            <div style={{ flex: 1, minHeight: 0 }}><ChannelServerGate channel={channel}><ChannelBody channel={channel} panel={props} /></ChannelServerGate></div>
          </div>
        );
      }}
    </QueryState>
  );
}
