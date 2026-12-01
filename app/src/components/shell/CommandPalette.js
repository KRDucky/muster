import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { Command } from 'cmdk';
import * as Dialog from '@radix-ui/react-dialog';
import { useQueries } from '@tanstack/react-query';
import { services } from '@/services/container';
import { qk, useCommunities } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { useSettings } from '@/stores/settingsStore';
import { useSession } from '@/stores/sessionStore';
import { useWorkspaces } from '@/stores/workspaceStore';
import { MODULES } from '@/features/workspaces/registry';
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
    const run = (fn) => () => { close(); fn(); };
    const themes = ['dark', 'light', 'oled', 'contrast', 'system'];
    return (_jsx(Dialog.Root, { open: open, onOpenChange: (o) => useUi.getState().set({ paletteOpen: o }), children: _jsxs(Dialog.Portal, { children: [_jsx(Dialog.Overlay, { className: "mu-overlay", style: { background: 'rgb(0 0 0 / .35)' } }), _jsxs(Dialog.Content, { className: "mu-dialog", style: { top: 72, transform: 'translateX(-50%)', width: 'min(640px, 92vw)' }, "aria-describedby": undefined, children: [_jsx(Dialog.Title, { className: "mu-sr-only", children: "Command palette" }), _jsxs(Command, { label: "Command palette", loop: true, children: [_jsx(Command.Input, { autoFocus: true, placeholder: "Jump to a channel, workspace or module, or type a command", className: "mu-input", style: { width: '100%', height: 46, border: 0, borderBottom: '1px solid var(--mu-line)', borderRadius: 0, fontSize: 14 } }), _jsxs(Command.List, { style: { maxHeight: '60vh', overflow: 'auto', padding: '4px 0' }, children: [_jsx(Command.Empty, { style: { padding: 24, textAlign: 'center', color: 'var(--mu-text-3)' }, children: "No matches." }), _jsx(Command.Group, { heading: "Channels", children: channels.map((c) => { const M = CHANNEL_TYPE_META[c.type]; return _jsxs(Command.Item, { value: `${c.name} ${communities.find((x) => x.id === c.communityId)?.name ?? ''}`, onSelect: run(() => void openChannel(c.id)), className: "mu-row", children: [_jsx(M.icon, { size: 16, "aria-hidden": true }), c.name, _jsx("span", { style: { color: 'var(--mu-text-3)', fontSize: 12 }, children: communities.find((x) => x.id === c.communityId)?.name })] }, c.id); }) }), _jsx(Command.Group, { heading: "Workspaces", children: workspaces.map((w) => _jsx(Command.Item, { value: `workspace ${w.name}`, onSelect: run(() => useWorkspaces.getState().activate(w.id)), className: "mu-row", children: w.name }, w.id)) }), _jsx(Command.Group, { heading: "Add module", children: MODULES.map((m) => _jsxs(Command.Item, { value: `add ${m.title}`, onSelect: run(() => openModule(m.id)), className: "mu-row", children: [_jsx(m.icon, { size: 16, "aria-hidden": true }), "Add ", m.title] }, m.id)) }), _jsxs(Command.Group, { heading: "Commands", children: [_jsx(Command.Item, { onSelect: run(() => useWorkspaces.getState().setEditing(!useWorkspaces.getState().editing)), className: "mu-row", children: "Customize layout" }), _jsx(Command.Item, { onSelect: run(() => useSession.getState().toggleMute()), className: "mu-row", children: "Toggle mute" }), _jsx(Command.Item, { onSelect: run(() => useSession.getState().toggleDeafen()), className: "mu-row", children: "Toggle deafen" }), _jsx(Command.Item, { onSelect: run(() => { const t = useSettings.getState().theme; useSettings.getState().set({ theme: themes[(themes.indexOf(t) + 1) % themes.length] }); }), className: "mu-row", children: "Switch theme" }), _jsx(Command.Item, { onSelect: run(() => useUi.getState().set({ preferencesOpen: true })), className: "mu-row", children: "Preferences" })] })] })] })] })] }) }));
}
