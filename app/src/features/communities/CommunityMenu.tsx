import { useState } from 'react';
import * as Menu from '@radix-ui/react-dropdown-menu';
import { ChevronDown, PlugZap, Settings, UserPlus } from 'lucide-react';
import type { Community } from '@/types/models';
import { openModule } from '@/features/workspaces/actions';
import { InviteDialog } from './CommunityDialogs';
import { canManageStructure } from './StructureDialogs';

/** The community's name over its channel list, opening what concerns the whole community (as Guilded's server menu). */
export function CommunityMenu({ community }: { community: Community }) {
  const [inviting, setInviting] = useState(false);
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
          </Menu.Content>
        </Menu.Portal>
      </Menu.Root>
      <InviteDialog key={community.id} communityId={community.id} open={inviting} onOpenChange={setInviting} />
    </>
  );
}
