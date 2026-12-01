import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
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
function Wordmark() {
    return (_jsxs("span", { style: { display: 'flex', alignItems: 'center', gap: 8, padding: '0 10px 0 2px' }, "aria-label": "Muster", children: [_jsx("span", { "aria-hidden": true, style: { width: 15, height: 15, border: '2px solid var(--mu-accent)', borderRadius: 2, position: 'relative' }, children: _jsx("span", { style: { position: 'absolute', left: 2, top: 2, width: 5, height: 5, background: 'var(--mu-accent)' } }) }), _jsx("span", { style: { fontWeight: 650, fontSize: 14.5, letterSpacing: '-.02em' }, children: "muster" })] }));
}
function CommunitySwitcher() {
    const communities = useCommunities().data ?? [];
    const instances = useInstances().data ?? [];
    const activeId = useUi((s) => s.activeCommunityId);
    const active = communities.find((c) => c.id === activeId);
    const select = (id) => {
        useUi.getState().set({ activeCommunityId: id });
        const assigned = useWorkspaces.getState().workspaceForCommunity(id);
        if (assigned)
            useWorkspaces.getState().activate(assigned.id);
    };
    return (_jsxs(Popover.Root, { children: [_jsxs(Popover.Trigger, { className: "mu-btn", "aria-label": "Switch community", children: [active && _jsx(Avatar, { name: active.name, size: 22 }), _jsxs("span", { style: { display: 'flex', flexDirection: 'column', alignItems: 'flex-start', lineHeight: 1.1 }, children: [_jsx("strong", { style: { fontSize: 12 }, children: active?.name ?? 'Communities' }), _jsx("span", { className: "mu-mono", style: { fontSize: 10, color: 'var(--mu-text-3)' }, children: instances.find((i) => i.id === active?.instanceId)?.host })] }), _jsx(ChevronsUpDown, { size: 14, "aria-hidden": true })] }), _jsx(Popover.Portal, { children: _jsxs(Popover.Content, { className: "mu-menu", sideOffset: 4, align: "start", style: { width: 340 }, children: [instances.filter((i) => communities.some((c) => c.instanceId === i.id)).map((i) => (_jsx(Section, { label: i.host, note: i.trust, children: communities.filter((c) => c.instanceId === i.id).map((c) => _jsx(Popover.Close, { asChild: true, children: _jsx(Row, { selected: c.id === activeId, onClick: () => select(c.id), leading: _jsx(Avatar, { name: c.name }), title: c.name, sub: `${c.onlineCount} online` }) }, c.id)) }, i.id))), _jsx("div", { style: { display: 'flex', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)' }, children: _jsx(Popover.Close, { asChild: true, children: _jsx(Button, { style: { flex: 1, justifyContent: 'center' }, onClick: () => openModule('discover'), children: "Discover communities" }) }) })] }) })] }));
}
export function TitleBar() {
    const editing = useWorkspaces((s) => s.editing);
    const locked = useWorkspaces((s) => s.workspaces.find((w) => w.id === s.activeId)?.locked ?? false);
    const unread = (useNotifications().data ?? []).filter((n) => !n.read).length;
    const gameMode = useSettings((s) => s.gameMode);
    const me = useMe().data;
    return (_jsxs("header", { className: "mu-titlebar", children: [_jsx(IconButton, { icon: Menu, label: "Application menu", onClick: () => useUi.getState().set({ preferencesOpen: true }) }), _jsx(Wordmark, {}), _jsx(CommunitySwitcher, {}), _jsx(WorkspaceMenu, {}), _jsx("span", { style: { flex: 1 } }), _jsxs("button", { type: "button", className: "mu-btn", style: { width: 'min(440px, 30vw)', color: 'var(--mu-text-3)' }, onClick: () => useUi.getState().set({ paletteOpen: true }), children: [_jsx(Search, { size: 16, "aria-hidden": true }), _jsx("span", { style: { flex: 1, textAlign: 'left' }, children: "Search channels, people, documents, commands" }), _jsx("kbd", { className: "mu-mono", style: { fontSize: 10 }, children: "Ctrl K" })] }), _jsx("span", { style: { flex: 1 } }), _jsx(Button, { icon: editing ? Check : LayoutDashboard, variant: editing ? 'primary' : undefined, disabled: locked, "aria-pressed": editing, onClick: () => useWorkspaces.getState().setEditing(!editing), children: locked ? 'Locked' : editing ? 'Done' : 'Customize' }), _jsxs(Popover.Root, { children: [_jsx(Popover.Trigger, { asChild: true, children: _jsxs("button", { type: "button", className: "mu-icon-btn", "aria-label": `Notifications${unread ? `, ${unread} unread` : ''}`, style: { position: 'relative' }, children: [gameMode ? _jsx(BellOff, { size: 19 }) : _jsx(Bell, { size: 19 }), !gameMode && unread > 0 && _jsx("span", { className: "mu-badge", "data-tone": "accent", style: { position: 'absolute', top: 0, right: -2, minWidth: 15, height: 15, fontSize: 9.5 }, children: unread })] }) }), _jsx(Popover.Portal, { children: _jsx(Popover.Content, { className: "mu-menu", sideOffset: 4, align: "end", style: { width: 400, maxHeight: '70vh', display: 'flex' }, children: _jsx(NotificationsPanel, {}) }) })] }), me && _jsx(Avatar, { name: me.displayName, presence: me.presence }), _jsxs("div", { role: "group", "aria-label": "Window controls", style: { display: 'flex', height: '100%', marginLeft: 4 }, children: [_jsx(IconButton, { icon: Minus, label: "Minimize", onClick: () => void desktop().window.minimize() }), _jsx(IconButton, { icon: Square, label: "Maximize", onClick: () => void desktop().window.toggleMaximize() }), _jsx(IconButton, { icon: X, label: "Close", onClick: () => void desktop().window.close() })] })] }));
}
export function EditBar() {
    const editing = useWorkspaces((s) => s.editing);
    if (!editing)
        return null;
    return (_jsxs("div", { className: "mu-editbar", role: "region", "aria-label": "Layout editing", children: [_jsx("strong", { children: "Customizing layout" }), _jsx("span", { style: { color: 'var(--mu-text-2)', fontSize: 12, flex: 1 }, children: "Drag tabs onto dock targets. Drag dividers to resize. Keyboard: Alt+Shift+Arrows moves the active panel." }), _jsx(Button, { onClick: () => useUi.getState().set({ libraryOpen: true }), children: "Module library" }), _jsx(Button, { onClick: () => { const s = useWorkspaces.getState(); s.setLocked(s.activeId, true); }, children: "Lock layout" }), _jsx(Button, { variant: "primary", onClick: () => useWorkspaces.getState().setEditing(false), children: "Done" })] }));
}
/** Overview scope filter: aggregate across communities or focus one. Only shown on the Overview preset. */
export function OverviewScopeBar() {
    const preset = useWorkspaces((s) => s.workspaces.find((w) => w.id === s.activeId)?.basePresetId);
    const scope = useUi((s) => s.overviewScope);
    const communities = useCommunities().data ?? [];
    if (preset !== 'overview')
        return null;
    return (_jsxs("div", { role: "toolbar", "aria-label": "Overview scope", style: { height: 34, flex: 'none', display: 'flex', alignItems: 'center', gap: 6, padding: '0 10px', borderBottom: '1px solid var(--mu-line)' }, children: [_jsx("span", { className: "mu-section-label", style: { padding: 0 }, children: "Showing" }), [{ id: 'all', name: 'All communities' }, ...communities].map((c) => _jsx("button", { type: "button", className: "mu-chip", "aria-pressed": scope === c.id, onClick: () => useUi.getState().set({ overviewScope: c.id }), children: c.name }, c.id))] }));
}
