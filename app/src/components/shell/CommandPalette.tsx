import { Command } from 'cmdk';
import * as Dialog from '@radix-ui/react-dialog';
import { useQueries } from '@tanstack/react-query';
import { services } from '@/services/container';
import { qk, useCapabilities, useCommunities } from '@/hooks/queries';
import { PANEL_MODULE, isModuleEnabled } from '@/types/capabilities';
import { useUi } from '@/stores/uiStore';
import { useSettings, type Theme } from '@/stores/settingsStore';
import { useSession } from '@/stores/sessionStore';
import { useWorkspaces } from '@/stores/workspaceStore';
import { MODULES } from '@/features/workspaces/modules';
import { openChannel, openModule } from '@/features/workspaces/actions';
import { CHANNEL_TYPE_META } from '@/features/channels/channelTypes';

/** Ctrl+K: channels across all communities, workspaces, modules and commands. Built on cmdk. */
export function CommandPalette() {
  const open = useUi((s) => s.paletteOpen);
  const close = () => useUi.getState().set({ paletteOpen: false });
  const communities = useCommunities().data ?? [];
  const channelLists = useQueries({ queries: communities.map((c) => ({ queryKey: qk.channels(c.id), queryFn: () => services().communities.getChannels(c.id) })) });
  const channels = channelLists.flatMap((q) => q.data ?? []);
  const workspaces = useWorkspaces((s) => s.workspaces);
  const active = useUi((s) => s.activeCommunityId);
  const caps = useCapabilities(communities.find((c) => c.id === active)?.instanceId).data;
  const run = (fn: () => void) => () => { close(); fn(); };
  const themes: Theme[] = ['dark', 'light', 'oled', 'contrast', 'system'];

  return (
    <Dialog.Root open={open} onOpenChange={(o) => useUi.getState().set({ paletteOpen: o })}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" style={{ background: 'rgb(0 0 0 / .35)' }} />
        <Dialog.Content className="mu-dialog" style={{ top: 72, transform: 'translateX(-50%)', width: 'min(640px, 92vw)' }} aria-describedby={undefined}>
          <Dialog.Title className="mu-sr-only">Command palette</Dialog.Title>
          <Command label="Command palette" loop>
            <Command.Input autoFocus placeholder="Jump to a channel, workspace or module, or type a command" className="mu-input" style={{ width: '100%', height: 46, border: 0, borderBottom: '1px solid var(--mu-line)', borderRadius: 0, fontSize: 14 }} />
            <Command.List style={{ maxHeight: '60vh', overflow: 'auto', padding: '4px 0' }}>
              <Command.Empty style={{ padding: 24, textAlign: 'center', color: 'var(--mu-text-3)' }}>No matches.</Command.Empty>
              <Command.Group heading="Channels">
                {channels.map((c) => { const M = CHANNEL_TYPE_META[c.type]; return <Command.Item key={c.id} value={`${c.name} ${communities.find((x) => x.id === c.communityId)?.name ?? ''}`} onSelect={run(() => void openChannel(c.id))} className="mu-row"><M.icon size={16} aria-hidden />{c.name}<span style={{ color: 'var(--mu-text-3)', fontSize: 12 }}>{communities.find((x) => x.id === c.communityId)?.name}</span></Command.Item>; })}
              </Command.Group>
              <Command.Group heading="Workspaces">
                {workspaces.map((w) => <Command.Item key={w.id} value={`workspace ${w.name}`} onSelect={run(() => useWorkspaces.getState().activate(w.id))} className="mu-row">{w.name}</Command.Item>)}
              </Command.Group>
              <Command.Group heading="Add module">
                {MODULES.filter((m) => isModuleEnabled(caps, PANEL_MODULE[m.id])).map((m) => <Command.Item key={m.id} value={`add ${m.title}`} onSelect={run(() => openModule(m.id))} className="mu-row"><m.icon size={16} aria-hidden />Add {m.title}</Command.Item>)}
              </Command.Group>
              <Command.Group heading="Commands">
                <Command.Item onSelect={run(() => useWorkspaces.getState().setEditing(!useWorkspaces.getState().editing))} className="mu-row">Customize layout</Command.Item>
                <Command.Item onSelect={run(() => useSession.getState().toggleMute())} className="mu-row">Toggle mute</Command.Item>
                <Command.Item onSelect={run(() => useSession.getState().toggleDeafen())} className="mu-row">Toggle deafen</Command.Item>
                <Command.Item onSelect={run(() => { const t = useSettings.getState().theme; useSettings.getState().set({ theme: themes[(themes.indexOf(t) + 1) % themes.length]! }); })} className="mu-row">Switch theme</Command.Item>
                <Command.Item onSelect={run(() => useUi.getState().set({ preferencesOpen: true }))} className="mu-row">Preferences</Command.Item>
              </Command.Group>
            </Command.List>
          </Command>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
