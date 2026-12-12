import * as Popover from '@radix-ui/react-popover';
import { Bell, BellOff, Menu, Minus, Search, Square, X } from 'lucide-react';
import { desktop } from '@/services/container';
import { useCommunities, useNotifications } from '@/hooks/queries';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { IconButton } from '@/components/ui/primitives';
import { NotificationsPanel } from '@/features/overview/OverviewPanels';
import { PresetTabs } from './PresetTabs';
import { CommunityRail } from './CommunityRail';
import { useNarrow } from '@/features/workspaces/narrow';
import { AccountMenu } from './AccountMenu';
import { unreadCount } from '@/lib/notifications';

function Wordmark() {
  return (
    <span style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '0 10px 0 2px' }} aria-label="Muster">
      <span aria-hidden style={{ width: 15, height: 15, border: '2px solid var(--mu-accent)', borderRadius: 2, position: 'relative' }}><span style={{ position: 'absolute', left: 2, top: 2, width: 5, height: 5, background: 'var(--mu-accent)' }} /></span>
      <span className="mu-hide-narrow" style={{ fontWeight: 650, fontSize: 14.5, letterSpacing: '-.02em' }}>muster</span>
    </span>
  );
}

export function TitleBar() {
  const narrow = useNarrow();
  const unread = unreadCount(useNotifications().data ?? []);
  const gameMode = useSettings((s) => s.gameMode);
  const activeCommunity = useUi((s) => s.activeCommunityId);
  const serverId = useCommunities().data?.find((c) => c.id === activeCommunity)?.instanceId;
  return (
    <header className="mu-titlebar">
      <IconButton icon={Menu} label="Application menu" onClick={() => useUi.getState().set({ preferencesOpen: true })} />
      <Wordmark />
      {narrow && <CommunityRail />}
      {import.meta.env.VITE_API_MODE !== 'http' && <span className="mu-tag">Mock</span>}
      <PresetTabs />
      <span style={{ flex: 1 }} />
      <button type="button" className="mu-btn mu-tb-search" aria-label="Search channels, people, documents, commands (Ctrl K)" style={{ color: 'var(--mu-text-3)' }} onClick={() => useUi.getState().set({ paletteOpen: true })}>
        <Search size={16} aria-hidden /><span className="mu-hide-compact" style={{ flex: 1, textAlign: 'left' }}>Search channels, people, documents, commands</span><kbd className="mu-mono mu-hide-compact" style={{ fontSize: 10 }}>Ctrl K</kbd>
      </button>
      <span style={{ flex: 1 }} />
      <Popover.Root>
        <Popover.Trigger asChild><button type="button" className="mu-icon-btn" aria-label={`Notifications${unread ? `, ${unread} unread` : ''}`} style={{ position: 'relative' }}>{gameMode ? <BellOff size={19} /> : <Bell size={19} />}{!gameMode && unread > 0 && <span className="mu-badge" data-tone="accent" style={{ position: 'absolute', top: 0, right: -2, minWidth: 15, height: 15, fontSize: 9.5 }}>{unread}</span>}</button></Popover.Trigger>
        <Popover.Portal><Popover.Content className="mu-menu" sideOffset={4} align="end" style={{ width: 400, maxHeight: '70vh', display: 'flex' }}><NotificationsPanel /></Popover.Content></Popover.Portal>
      </Popover.Root>
      <AccountMenu serverId={serverId} />
      {/* The browser draws its own window frame. */}
      {desktop().isNative && <fieldset aria-label="Window controls" style={{ border: 0, padding: 0, margin: 0, display: 'flex', height: '100%', marginLeft: 4 }}>
        <IconButton icon={Minus} label="Minimize" onClick={() => void desktop().window.minimize()} />
        <IconButton icon={Square} label="Maximize" onClick={() => void desktop().window.toggleMaximize()} />
        <IconButton icon={X} label="Close" onClick={() => void desktop().window.close()} />
      </fieldset>}
    </header>
  );
}
