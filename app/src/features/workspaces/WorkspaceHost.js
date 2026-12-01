import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useCallback, useEffect, useRef } from 'react';
import { DockviewReact } from 'dockview-react';
import 'dockview-react/dist/styles/dockview.css';
import { ExternalLink, Maximize2, Minimize2, PanelTop, Plus, X } from 'lucide-react';
import { desktop } from '@/services/container';
import { useWorkspaces } from '@/stores/workspaceStore';
import { useUi } from '@/stores/uiStore';
import { IconButton } from '@/components/ui/primitives';
import { dockviewComponents } from './registry';
import { applyPreset } from './layout';
import { getPreset } from './presets';
import { bindDockviewApi } from './actions';
/** Group header actions. Customization controls only render while editing. */
function HeaderActions({ group, containerApi }) {
    const editing = useWorkspaces((s) => s.editing);
    const maximized = group.api.isMaximized();
    const toast = useUi((s) => s.toast);
    const detach = async () => {
        const panel = group.activePanel;
        if (!panel)
            return;
        const opened = await desktop().window.openDetached({ label: panel.id, title: panel.title ?? 'Muster', width: 640, height: 480 });
        if (opened)
            return; // native window renders the panel; TODO(tauri): close here and sync state via store events
        try {
            await containerApi.addPopoutGroup(group);
        }
        catch {
            containerApi.addFloatingGroup(group);
            toast('Opened as a floating panel (popout windows are blocked).');
        }
    };
    return (_jsxs("div", { style: { display: 'flex', alignItems: 'center', height: '100%', padding: '0 3px' }, children: [editing && _jsx(IconButton, { icon: Plus, label: "Add module to this group", onClick: () => useUi.getState().set({ libraryOpen: true }) }), editing && _jsx(IconButton, { icon: PanelTop, label: "Float panel", onClick: () => group.activePanel && containerApi.addFloatingGroup(group.activePanel) }), editing && _jsx(IconButton, { icon: ExternalLink, label: "Detach into window", onClick: () => void detach() }), _jsx(IconButton, { icon: maximized ? Minimize2 : Maximize2, label: maximized ? 'Restore panel' : 'Maximize panel', onClick: () => (maximized ? group.api.exitMaximized() : group.api.maximize()) }), editing && _jsx(IconButton, { icon: X, label: "Close group (sessions keep running)", onClick: () => group.panels.slice().forEach((p) => p.api.close()) })] }));
}
/**
 * Hosts Dockview for the active workspace: restores the saved layout (or builds the preset),
 * persists every layout change, and applies lock / edit mode.
 */
export function WorkspaceHost() {
    const apiRef = useRef(null);
    const activeId = useWorkspaces((s) => s.activeId);
    const resetNonce = useWorkspaces((s) => s.resetNonce);
    const editing = useWorkspaces((s) => s.editing);
    const locked = useWorkspaces((s) => s.workspaces.find((w) => w.id === s.activeId)?.locked ?? false);
    const saveTimer = useRef(undefined);
    const loading = useRef(false);
    const load = useCallback((api) => {
        const ws = useWorkspaces.getState().workspaces.find((w) => w.id === useWorkspaces.getState().activeId);
        if (!ws)
            return;
        loading.current = true;
        try {
            if (ws.layout)
                api.fromJSON(ws.layout);
            else
                applyPreset(api, getPreset(ws.basePresetId));
        }
        catch (e) {
            console.warn('Saved layout could not be restored; using preset', e);
            applyPreset(api, getPreset(ws.basePresetId));
        }
        finally {
            loading.current = false;
        }
    }, []);
    const onReady = (e) => {
        apiRef.current = e.api;
        bindDockviewApi(e.api);
        load(e.api);
        e.api.onDidLayoutChange(() => {
            if (loading.current)
                return;
            clearTimeout(saveTimer.current);
            saveTimer.current = setTimeout(() => {
                const st = useWorkspaces.getState();
                st.saveLayout(st.activeId, e.api.toJSON());
            }, 400);
        });
    };
    useEffect(() => { if (apiRef.current)
        load(apiRef.current); }, [activeId, resetNonce, load]);
    useEffect(() => {
        if (apiRef.current)
            bindDockviewApi(apiRef.current);
        return () => bindDockviewApi(null);
    }, []);
    useEffect(() => {
        const api = apiRef.current;
        if (!api)
            return;
        api.updateOptions({ disableDnd: locked || !editing });
        api.groups.forEach((g) => { g.locked = locked ? 'no-drop-target' : false; });
    }, [editing, locked]);
    return (_jsx("div", { className: `mu-workspace${editing ? ' mu-editing' : ''}`, children: _jsx(DockviewReact, { className: "dockview-theme-muster", components: dockviewComponents, rightHeaderActionsComponent: HeaderActions, onReady: onReady, disableDnd: !editing, floatingGroupBounds: "boundedWithinViewport" }) }));
}
