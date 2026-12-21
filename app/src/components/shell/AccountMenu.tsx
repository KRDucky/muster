import * as Menu from '@radix-ui/react-dropdown-menu';
import { Code, Server, Settings, ShieldCheck } from 'lucide-react';
import { openModule } from '@/features/workspaces/actions';
import type { Id } from '@/types/models';
import { useAccount, useCapabilities, useMe } from '@/hooks/queries';
import { PROJECT_SOURCE_URL, hasFeature } from '@/types/capabilities';
import { useUi } from '@/stores/uiStore';
import { Avatar } from '@/components/ui/primitives';

/**
 * The avatar menu. Instance administrators of the active community's server also get its admin
 * dashboard, which the server serves at its own origin (so it opens in its own tab).
 */
/** The server's admin dashboard (`<server>/admin`) when I administer that server and it serves one; else null. */
export function useAdminDashboard(serverId: Id | undefined): string | null {
  const account = useAccount(serverId ?? '').data;
  const caps = useCapabilities(serverId).data;
  return serverId && account?.isInstanceAdmin && hasFeature(caps, 'admin.web') ? new URL('/admin', serverId).toString() : null;
}

export function AccountMenu({ serverId }: { serverId: Id | undefined }) {
  const me = useMe(serverId).data;
  const account = useAccount(serverId ?? '').data;
  const dashboard = useAdminDashboard(serverId);
  const source = useCapabilities(serverId).data?.sourceUrl ?? PROJECT_SOURCE_URL;
  return (
    <Menu.Root>
      <Menu.Trigger className="mu-icon-btn" aria-label="Account menu" style={{ width: 'auto', padding: 2 }}>
        <Avatar name={me?.displayName ?? account?.displayName ?? '?'} presence={me?.presence} />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content className="mu-menu" sideOffset={4} align="end" style={{ minWidth: 220, padding: 4 }}>
          {account && <Menu.Label className="mu-section-label" style={{ padding: '6px 8px' }}>{account.displayName} · @{account.username}</Menu.Label>}
          <Menu.Item className="mu-row" onSelect={() => useUi.getState().set({ preferencesOpen: true })}><Settings size={15} aria-hidden />Preferences</Menu.Item>
          <Menu.Item className="mu-row" onSelect={() => openModule('connections')}><Server size={15} aria-hidden />Servers</Menu.Item>
          {dashboard && (
            <Menu.Item className="mu-row" asChild>
              <a href={dashboard} target="_blank" rel="noopener noreferrer"><ShieldCheck size={15} aria-hidden />Server admin dashboard</a>
            </Menu.Item>
          )}
          {/* AGPL-3.0 section 13: everyone using the server is offered its source. */}
          <Menu.Item className="mu-row" asChild>
            <a href={source} target="_blank" rel="noopener noreferrer"><Code size={15} aria-hidden />Source code (AGPL)</a>
          </Menu.Item>
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}
