import { useState } from 'react';
import * as Menu from '@radix-ui/react-dropdown-menu';
import { useQueryClient } from '@tanstack/react-query';
import { ChevronDown, LogOut, PlugZap, Settings, ShieldCheck, UserPlus } from 'lucide-react';
import type { Community } from '@/types/models';
import { openModule } from '@/features/workspaces/actions';
import { InviteDialog } from './CommunityDialogs';
import { canManageStructure } from './StructureDialogs';
import { qk } from '@/hooks/queries';
import { services } from '@/services/container';
import { useUi } from '@/stores/uiStore';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { useAdminDashboard } from '@/components/shell/AccountMenu';

/** The community's name over its channel list, opening what concerns the whole community (as Guilded's server menu). */
export function CommunityMenu({ community }: { community: Community }) {
  const [inviting, setInviting] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const dashboard = useAdminDashboard(community.instanceId);
  const qc = useQueryClient();
  // The owner can't leave: they hand the community over first (API.md "Members").
  const canLeave = community.myRole !== 'Owner';
  const leave = async () => {
    try {
      await services().communities.leaveCommunity(community.id);
      await qc.invalidateQueries({ queryKey: qk.communities });
    } catch (error) {
      useUi.getState().toast(`Leaving failed: ${error instanceof Error ? error.message : 'try again'}`);
    }
  };
  return (
    <>
      <Menu.Root>
        <Menu.Trigger className="mu-row mu-community-menu" aria-label={`${community.name}, community menu`}>
          <strong style={{ flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', textAlign: 'left' }}>{community.name}</strong>
          <ChevronDown size={16} aria-hidden />
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Content className="mu-menu" sideOffset={4} align="start" style={{ minWidth: 220, padding: 4 }}>
            <Menu.Item className="mu-row" onSelect={() => setInviting(true)}><UserPlus size={15} aria-hidden />Invite people</Menu.Item>
            {canManageStructure(community) && <Menu.Item className="mu-row" onSelect={() => openModule('administration')}><Settings size={15} aria-hidden />Community settings</Menu.Item>}
            <Menu.Item className="mu-row" onSelect={() => openModule('capabilities')}><PlugZap size={15} aria-hidden />Server capabilities</Menu.Item>
            {dashboard && (
              <Menu.Item className="mu-row" asChild>
                <a href={dashboard} target="_blank" rel="noopener noreferrer"><ShieldCheck size={15} aria-hidden />Server admin dashboard</a>
              </Menu.Item>
            )}
            {canLeave && <Menu.Item className="mu-row" onSelect={() => setLeaving(true)}><LogOut size={15} aria-hidden />Leave community</Menu.Item>}
          </Menu.Content>
        </Menu.Portal>
      </Menu.Root>
      <InviteDialog key={community.id} communityId={community.id} open={inviting} onOpenChange={setInviting} />
      {canLeave && <ConfirmDialog open={leaving} onOpenChange={setLeaving} title={`Leave ${community.name}?`} body="You can come back with a new invite." confirmLabel="Leave" onConfirm={leave} />}
    </>
  );
}
