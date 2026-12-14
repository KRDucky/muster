import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { MessageSquare } from 'lucide-react';
import type { User } from '@/types/models';
import { services } from '@/services/container';
import { toProblem } from '@/services/http/serverAccess';
import { qk, useCommunities, useMe, useMembers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { openConversation } from '@/features/workspaces/actions';

/** Why the server would not start a conversation, in words (API.md "Direct messages"). */
function refusal(code: string, status: number | undefined, name: string, fallback: string): string {
  if (code === 'no_shared_community') return 'You can only message people who share a community with you.';
  if (code === 'direct_messages_closed') return `${name} isn't accepting new conversations.`;
  if (status === 429) return "You've started a lot of conversations recently. Try again in a few minutes.";
  return fallback;
}

/** The active community's members; Message opens (or starts) a conversation on the community's server. */
export function MembersPanel() {
  const active = useUi((s) => s.activeCommunityId);
  const community = useCommunities().data?.find((c) => c.id === active);
  const serverId = community?.instanceId;
  const query = useMembers(active);
  const me = useMe(serverId).data;
  // A refusal belongs to the community it happened in: another community doesn't show it.
  const [refused, setRefused] = useState<{ community: string; text: string } | null>(null);
  const problem = refused?.community === active ? refused.text : null;
  const qc = useQueryClient();
  const message = async (u: User) => {
    if (!serverId) return;
    setRefused(null);
    try {
      const channel = await services().communities.openDirect(serverId, u.id);
      // A conversation started just now is not in the loaded list yet.
      await qc.invalidateQueries({ queryKey: qk.dms });
      openConversation(channel.id);
    } catch (error) {
      const p = toProblem(error, serverId);
      setRefused({ community: active, text: refusal(p.code, p.status, u.displayName, p.message) });
    }
  };
  return (
    <div className="mu-panel mu-panel-scroll">
      {problem && <p role="alert" className="mu-error-text" style={{ margin: 8, fontSize: 12 }}>{problem}</p>}
      <QueryState query={query} isEmpty={(l) => !l.length} empty={{ title: 'No members to show', body: 'Pick a community to see its members.' }}>
        {(list) => (
          <Section label={community ? `${community.name} · ${list.length}` : 'Members'}>
            {list.map((u) => (
              <Row key={u.id} leading={<Avatar name={u.displayName} presence={u.presence} />} title={u.displayName} sub={`@${u.handle}`}
                trailing={me && u.id !== me.id ? <IconButton icon={MessageSquare} label={`Message ${u.displayName}`} onClick={() => void message(u)} /> : null} />
            ))}
          </Section>
        )}
      </QueryState>
    </div>
  );
}
