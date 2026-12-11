import { useState } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { Bell, BellOff, Check, ChevronsUpDown, LayoutDashboard, Menu, Minus, Search, Square, X } from 'lucide-react';
import { desktop } from '@/services/container';
import { useCommunities, useInstances, useMe, useNotifications } from '@/hooks/queries';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { useWorkspaces } from '@/stores/workspaceStore';
import { Avatar, Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { WorkspaceMenu } from '@/features/workspaces/WorkspaceMenu';
import { NotificationsPanel } from '@/features/overview/OverviewPanels';
import { openModule } from '@/features/workspaces/actions';
import { unreadCount } from '@/lib/notifications';
import { CreateCommunityDialog, JoinCommunityDialog } from '@/features/communities/CommunityDialogs';

function Wordmark() {
  return (
    <span style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '0 10px 0 2px' }} aria-label="Muster">
      <span aria-hidden style={{ width: 15, height: 15, border: '2px solid var(--mu-accent)', borderRadius: 2, position: 'relative' }}><span style={{ position: 'absolute', left: 2, top: 2, width: 5, height: 5, background: 'var(--mu-accent)' }} /></span>
      <span className="mu-hide-narrow" style={{ fontWeight: 650, fontSize: 14.5, letterSpacing: '-.02em' }}>muster</span>
    </span>
  );
}

export function CommunitySwitcher() {
  const [dialog, setDialog] = useState<'create' | 'join' | null>(null);
  const close = (open: boolean) => { if (!open) setDialog(null); };
  const communities = useCommunities().data ?? [];
  const instances = useInstances().data ?? [];
  const activeId = useUi((s) => s.activeCommunityId);
  const active = communities.find((c) => c.id === activeId);
  const select = (id: string) => {
    useUi.getState().set({ activeCommunityId: id });
    const assigned = useWorkspaces.getState().workspaceForCommunity(id);
    if (assigned) useWorkspaces.getState().activate(assigned.id);
  };
  return (
    <>
    <Popover.Root>
      <Popover.Trigger className="mu-btn" aria-label="Switch community">
        {active && <Avatar name={active.name} size={22} />}
        <span className="mu-hide-narrow" style={{ display: 'flex', flexDirection: 'column', alignItems: 'flex-start', lineHeight: 1.1 }}><strong style={{ fontSize: 12 }}>{active?.name ?? 'Communities'}</strong><span className="mu-mono" style={{ fontSize: 10, color: 'var(--mu-text-3)' }}>{instances.find((i) => i.id === active?.instanceId)?.host}</span></span>
        <ChevronsUpDown size={14} aria-hidden />
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content className="mu-menu" sideOffset={4} align="start" style={{ width: 340 }}>
          {instances.filter((i) => communities.some((c) => c.instanceId === i.id)).map((i) => (
            <Section key={i.id} label={i.host} note={i.trustedByUser ? 'trusted by you' : undefined}>
              {communities.filter((c) => c.instanceId === i.id).map((c) => <Popover.Close asChild key={c.id}><Row selected={c.id === activeId} onClick={() => select(c.id)} leading={<Avatar name={c.name} />} title={c.name} sub={c.onlineCount !== null ? `${c.onlineCount} online` : `${c.memberCount.toLocaleString()} members`} /></Popover.Close>)}
            </Section>
          ))}
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)' }}>
            <Popover.Close asChild><Button style={{ flex: 1, justifyContent: 'center' }} onClick={() => setDialog('create')}>Create community</Button></Popover.Close>
            <Popover.Close asChild><Button style={{ flex: 1, justifyContent: 'center' }} onClick={() => setDialog('join')}>Join with invite</Button></Popover.Close>
            <Popover.Close asChild><Button style={{ flex: '1 0 100%', justifyContent: 'center' }} onClick={() => openModule('discover')}>Discover servers</Button></Popover.Close>
          </div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
    <CreateCommunityDialog open={dialog === 'create'} onOpenChange={close} />
    <JoinCommunityDialog open={dialog === 'join'} onOpenChange={close} />
    </>
  );
}

export function TitleBar() {
  const editing = useWorkspaces((s) => s.editing);
  const locked = useWorkspaces((s) => s.workspaces.find((w) => w.id === s.activeId)?.locked ?? false);
  const unread = unreadCount(useNotifications().data ?? []);
  const gameMode = useSettings((s) => s.gameMode);
  const activeCommunity = useUi((s) => s.activeCommunityId);
  const serverId = useCommunities().data?.find((c) => c.id === activeCommunity)?.instanceId;
  const me = useMe(serverId).data;
  return (
    <header className="mu-titlebar">
      <IconButton icon={Menu} label="Application menu" onClick={() => useUi.getState().set({ preferencesOpen: true })} />
      <Wordmark />
      <CommunitySwitcher />
      <WorkspaceMenu />
      <span style={{ flex: 1 }} />
      <button type="button" className="mu-btn mu-tb-search" aria-label="Search channels, people, documents, commands (Ctrl K)" style={{ color: 'var(--mu-text-3)' }} onClick={() => useUi.getState().set({ paletteOpen: true })}>
        <Search size={16} aria-hidden /><span className="mu-hide-compact" style={{ flex: 1, textAlign: 'left' }}>Search channels, people, documents, commands</span><kbd className="mu-mono mu-hide-compact" style={{ fontSize: 10 }}>Ctrl K</kbd>
      </button>
      <span style={{ flex: 1 }} />
      {/* Layout editing needs room: not offered on narrow screens, which show one panel at a time. */}
      <Button className="mu-hide-narrow" icon={editing ? Check : LayoutDashboard} variant={editing ? 'primary' : undefined} disabled={locked} aria-pressed={editing} aria-label={locked ? 'Layout locked' : editing ? 'Done customizing' : 'Customize layout'} onClick={() => useWorkspaces.getState().setEditing(!editing)}><span className="mu-hide-compact">{locked ? 'Locked' : editing ? 'Done' : 'Customize'}</span></Button>
      <Popover.Root>
        <Popover.Trigger asChild><button type="button" className="mu-icon-btn" aria-label={`Notifications${unread ? `, ${unread} unread` : ''}`} style={{ position: 'relative' }}>{gameMode ? <BellOff size={19} /> : <Bell size={19} />}{!gameMode && unread > 0 && <span className="mu-badge" data-tone="accent" style={{ position: 'absolute', top: 0, right: -2, minWidth: 15, height: 15, fontSize: 9.5 }}>{unread}</span>}</button></Popover.Trigger>
        <Popover.Portal><Popover.Content className="mu-menu" sideOffset={4} align="end" style={{ width: 400, maxHeight: '70vh', display: 'flex' }}><NotificationsPanel /></Popover.Content></Popover.Portal>
      </Popover.Root>
      {me && <Avatar name={me.displayName} presence={me.presence} />}
      {/* The browser draws its own window frame. */}
      {desktop().isNative && <fieldset aria-label="Window controls" style={{ border: 0, padding: 0, margin: 0, display: 'flex', height: '100%', marginLeft: 4 }}>
        <IconButton icon={Minus} label="Minimize" onClick={() => void desktop().window.minimize()} />
        <IconButton icon={Square} label="Maximize" onClick={() => void desktop().window.toggleMaximize()} />
        <IconButton icon={X} label="Close" onClick={() => void desktop().window.close()} />
      </fieldset>}
    </header>
  );
}

export function EditBar() {
  const editing = useWorkspaces((s) => s.editing);
  if (!editing) return null;
  return (
    <section className="mu-editbar" aria-label="Layout editing">
      <strong>Customizing layout</strong>
      <span style={{ color: 'var(--mu-text-2)', fontSize: 12, flex: 1 }}>Drag tabs onto dock targets. Drag dividers to resize. Keyboard: Alt+Shift+Arrows moves the active panel.</span>
      <Button onClick={() => useUi.getState().set({ libraryOpen: true })}>Module library</Button>
      <Button onClick={() => { const s = useWorkspaces.getState(); s.setLocked(s.activeId, true); }}>Lock layout</Button>
      <Button variant="primary" onClick={() => useWorkspaces.getState().setEditing(false)}>Done</Button>
    </section>
  );
}

/** Overview scope filter: aggregate across communities or focus one. Only shown on the Overview preset. */
export function OverviewScopeBar() {
  const preset = useWorkspaces((s) => s.workspaces.find((w) => w.id === s.activeId)?.basePresetId);
  const scope = useUi((s) => s.overviewScope);
  const communities = useCommunities().data ?? [];
  if (preset !== 'overview') return null;
  return (
    <div role="toolbar" aria-label="Overview scope" style={{ height: 34, flex: 'none', display: 'flex', alignItems: 'center', gap: 6, padding: '0 10px', borderBottom: '1px solid var(--mu-line)', overflowX: 'auto', whiteSpace: 'nowrap' }}>
      <span className="mu-section-label" style={{ padding: 0 }}>Showing</span>
      {[{ id: 'all', name: 'All communities' }, ...communities].map((c) => <button key={c.id} type="button" className="mu-chip" aria-pressed={scope === c.id} onClick={() => useUi.getState().set({ overviewScope: c.id })}>{c.name}</button>)}
    </div>
  );
}
