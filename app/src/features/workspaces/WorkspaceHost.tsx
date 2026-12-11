import { useCallback, useEffect, useLayoutEffect, useReducer, useRef, useState } from 'react';
import { DockviewReact, type DockviewReadyEvent, type IDockviewHeaderActionsProps } from 'dockview-react';
import type { DockviewApi } from 'dockview';
import 'dockview-react/dist/styles/dockview.css';
import { ExternalLink, Maximize2, Minimize2, PanelTop, Plus, X } from 'lucide-react';
import { desktop } from '@/services/container';
import { useWorkspaces } from '@/stores/workspaceStore';
import { useUi } from '@/stores/uiStore';
import { IconButton } from '@/components/ui/primitives';
import { dockviewComponents } from './registry';
import { applyPreset } from './layout';
import { getPreset } from './presets';
import { bindDockviewApi, unbindDockviewApi } from './actions';
import { createLayoutPersister, type LayoutPersister } from './persistence';
import { useNarrow, withoutMaximized } from './narrow';

/** Group header actions. Customization controls only render while editing. */
function HeaderActions({ group, containerApi }: IDockviewHeaderActionsProps) {
  const editing = useWorkspaces((s) => s.editing);
  const maximized = group.api.isMaximized();
  const narrow = useNarrow();
  const toast = useUi((s) => s.toast);
  const detach = async () => {
    const panel = group.activePanel;
    if (!panel) return;
    const opened = await desktop().window.openDetached({ label: panel.id, title: panel.title ?? 'Muster', width: 640, height: 480 });
    if (opened) return; // native window renders the panel; TODO(tauri): close here and sync state via store events
    try { await containerApi.addPopoutGroup(group); } catch { containerApi.addFloatingGroup(group); toast('Opened as a floating panel (popout windows are blocked).'); }
  };
  return (
    <div style={{ display: 'flex', alignItems: 'center', height: '100%', padding: '0 3px' }}>
      {editing && <IconButton icon={Plus} label="Add module to this group" onClick={() => useUi.getState().set({ libraryOpen: true })} />}
      {editing && <IconButton icon={PanelTop} label="Float panel" onClick={() => group.activePanel && containerApi.addFloatingGroup(group.activePanel)} />}
      {editing && <IconButton icon={ExternalLink} label="Detach into window" onClick={() => void detach()} />}
      {/* Narrow screens always show one group; restoring would squeeze every panel in. */}
      {!narrow && <IconButton icon={maximized ? Minimize2 : Maximize2} label={maximized ? 'Restore panel' : 'Maximize panel'} onClick={() => (maximized ? group.api.exitMaximized() : group.api.maximize())} />}
      {editing && <IconButton icon={X} label="Close group (sessions keep running)" onClick={() => group.panels.slice().forEach((p) => p.api.close())} />}
    </div>
  );
}

/** Narrow screens: which panel fills the screen. A native select suits touch and screen readers. */
function NarrowPanelPicker({ api }: { api: DockviewApi }) {
  const [, refresh] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    const subs = [api.onDidAddPanel(refresh), api.onDidRemovePanel(refresh), api.onDidActivePanelChange(refresh), api.onDidLayoutChange(refresh)];
    return () => subs.forEach((s) => s.dispose());
  }, [api]);
  return (
    <div className="mu-narrow-picker">
      <select aria-label="Panel" className="mu-input" value={api.activePanel?.id ?? ''} onChange={(e) => api.getPanel(e.target.value)?.api.setActive()}>
        {api.panels.map((p) => <option key={p.id} value={p.id}>{p.title ?? p.id}</option>)}
      </select>
    </div>
  );
}

const loadKey = () => { const s = useWorkspaces.getState(); return `${s.activeId}:${s.resetNonce}`; };

function applyLock(api: DockviewApi) {
  const s = useWorkspaces.getState();
  const locked = s.workspaces.find((w) => w.id === s.activeId)?.locked ?? false;
  api.updateOptions({ disableDnd: locked || !s.editing });
  api.groups.forEach((g) => { g.locked = locked ? 'no-drop-target' : false; });
}

/**
 * Hosts Dockview for the active workspace: restores the saved layout (or builds the preset),
 * persists layout changes to the workspace they belong to, and applies lock / edit mode.
 *
 * Lifecycle (React 19 StrictMode, Dockview 8):
 * - `attach` binds one Dockview instance: global API binding, layout listener, persister.
 *   It always tears down the previous binding first, so a re-fired onReady never leaks listeners.
 * - The mount effect re-attaches when StrictMode replays effects on a surviving instance,
 *   and tears down on unmount. `unbindDockviewApi` only clears its own instance.
 */
export function WorkspaceHost() {
  const apiRef = useRef<DockviewApi | null>(null);
  const persisterRef = useRef<LayoutPersister | null>(null);
  const teardownRef = useRef<(() => void) | null>(null);
  const loadedKeyRef = useRef<string | null>(null);
  const activeId = useWorkspaces((s) => s.activeId);
  const resetNonce = useWorkspaces((s) => s.resetNonce);
  const editing = useWorkspaces((s) => s.editing);
  const locked = useWorkspaces((s) => s.workspaces.find((w) => w.id === s.activeId)?.locked ?? false);
  const narrow = useNarrow();
  // Read by the layout persister; kept current after each commit, before any later save.
  const narrowRef = useRef(narrow);
  useLayoutEffect(() => { narrowRef.current = narrow; }, [narrow]);
  const [readyApi, setReadyApi] = useState<DockviewApi | null>(null);

  const load = useCallback((api: DockviewApi) => {
    const st = useWorkspaces.getState();
    const ws = st.workspaces.find((w) => w.id === st.activeId);
    if (!ws) return;
    const persister = persisterRef.current;
    persister?.beginLoad(ws.id); // flushes the previous workspace's pending save first
    try {
      if (ws.layout) api.fromJSON(ws.layout as Parameters<DockviewApi['fromJSON']>[0]);
      else applyPreset(api, getPreset(ws.basePresetId));
    } catch (e) {
      console.warn('Saved layout could not be restored; using preset', e);
      applyPreset(api, getPreset(ws.basePresetId));
    } finally {
      persister?.endLoad();
    }
    loadedKeyRef.current = loadKey();
    applyLock(api);
  }, []);

  const attach = useCallback((api: DockviewApi, opts: { reload: boolean }) => {
    teardownRef.current?.();
    apiRef.current = api;
    const persister = createLayoutPersister({ snapshot: () => (narrowRef.current ? withoutMaximized(api.toJSON()) : api.toJSON()), save: (id, layout) => useWorkspaces.getState().saveLayout(id, layout) });
    persisterRef.current = persister;
    bindDockviewApi(api);
    if (opts.reload) load(api);
    else { persister.beginLoad(useWorkspaces.getState().activeId); persister.endLoad(); }
    const sub = api.onDidLayoutChange(() => persister.changed());
    const onUnload = () => persister.flush();
    window.addEventListener('beforeunload', onUnload);
    teardownRef.current = () => {
      window.removeEventListener('beforeunload', onUnload);
      sub.dispose();
      persister.flush();
      persister.dispose();
      unbindDockviewApi(api);
      if (persisterRef.current === persister) persisterRef.current = null;
    };
  }, [load]);

  const onReady = (e: DockviewReadyEvent) => { attach(e.api, { reload: true }); setReadyApi(e.api); };

  useEffect(() => {
    // StrictMode replays effects without re-running onReady when Dockview keeps its instance.
    if (apiRef.current && !teardownRef.current) attach(apiRef.current, { reload: false });
    return () => { teardownRef.current?.(); teardownRef.current = null; };
  }, [attach]);

  useEffect(() => {
    const api = apiRef.current;
    if (api && loadedKeyRef.current !== `${activeId}:${resetNonce}`) load(api);
  }, [activeId, resetNonce, load]);

  useEffect(() => { if (apiRef.current) applyLock(apiRef.current); }, [editing, locked]);

  // Narrow: the active group fills the dock, following whichever panel becomes active. Wide again: the full layout.
  // Re-runs on workspace switch or reset (activeId, resetNonce), whose new layout starts un-maximized.
  useEffect(() => {
    const api = readyApi;
    if (!api) return;
    if (!narrow) {
      if (api.hasMaximizedGroup()) api.exitMaximizedGroup();
      return;
    }
    // Activating a panel in another group leaves maximized mode first, then reports the change.
    const show = () => {
      const group = api.activeGroup ?? api.groups[0];
      if (group && !group.api.isMaximized()) group.api.maximize();
    };
    show();
    const sub = api.onDidActivePanelChange(show);
    return () => sub.dispose();
  }, [narrow, readyApi, activeId, resetNonce]);

  return (
    <div className={`mu-workspace${editing ? ' mu-editing' : ''}`}>
      {narrow && readyApi && <NarrowPanelPicker api={readyApi} />}
      <DockviewReact className="dockview-theme-muster" components={dockviewComponents} rightHeaderActionsComponent={HeaderActions} onReady={onReady} disableDnd={!editing} floatingGroupBounds="boundedWithinViewport" />
    </div>
  );
}
