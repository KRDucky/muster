import { useCallback, useEffect, useReducer, useRef, useState } from 'react';
import { DockviewReact, type DockviewReadyEvent } from 'dockview-react';
import type { DockviewApi, DockviewGroupPanel, DockviewTheme } from 'dockview-react';
import 'dockview-react/dist/styles/dockview.css';

/** Floating cards: the gap between groups (px) matches `--mu-card-gap`. */
const CARDS: DockviewTheme = { name: 'muster', className: 'dockview-theme-muster', gap: 8 };
import { useChannels } from '@/hooks/queries';
import { useShell, useShellHydrated } from '@/stores/shellStore';
import { useUi } from '@/stores/uiStore';
import { dockviewComponents } from './registry';
import { applyPreset } from './layout';
import { buildPreset, layoutKey, liveMode, presetContext } from './presets';
import { applyPending, bindDockviewApi, retargetStaleChannel, unbindDockviewApi } from './actions';
import { useNarrow } from './narrow';

/** Narrow screens: which card fills the screen. A native select suits touch and screen readers. */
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

/** Cards, not tab groups: no tab strip, and nothing can be dropped on them. */
const lockGroup = (g: DockviewGroupPanel) => { g.model.header.hidden = true; g.locked = 'no-drop-target'; };

/** The workspace, once the saved shell has loaded: building from defaults first would rebuild on every reload. */
export function WorkspaceHost() {
  return useShellHydrated() ? <Workspace /> : <div className="mu-workspace" aria-busy="true" />;
}

/**
 * Hosts Dockview for the active view. Nobody arranges it: the view (a preset or Home) is built from
 * the active community's channels whenever the view, the community or its channel list changes,
 * with drag-and-drop off and every group's tab strip hidden. Layouts are not saved.
 */
function Workspace() {
  const apiRef = useRef<DockviewApi | null>(null);
  const builtKeyRef = useRef<string | null>(null);
  const view = useShell((s) => s.view);
  const nonce = useShell((s) => s.nonce);
  const lastText = useShell((s) => s.lastText);
  const community = useUi((s) => s.activeCommunityId);
  const channels = useChannels(community).data;
  const narrow = useNarrow();
  const [readyApi, setReadyApi] = useState<DockviewApi | null>(null);
  const ctx = presetContext(channels ?? [], lastText[community], liveMode());
  const key = layoutKey(view, community, channels, ctx, nonce);

  const build = useCallback((api: DockviewApi) => {
    applyPreset(api, buildPreset(view, ctx));
    api.groups.forEach(lockGroup);
    builtKeyRef.current = key;
    const pending = useShell.getState().takePending();
    if (pending) applyPending(api, pending);
  }, [ctx, view, key]);

  const onReady = (e: DockviewReadyEvent) => {
    apiRef.current = e.api;
    bindDockviewApi(e.api);
    e.api.onDidAddGroup(lockGroup); // lives as long as the api: Dockview disposes it with the instance
    build(e.api);
    setReadyApi(e.api);
  };

  useEffect(() => {
    const api = apiRef.current;
    if (api && builtKeyRef.current !== key) build(api);
  }, [key, build]);

  // A channel archived or deleted under the channel card: move the card, don't rebuild the layout.
  const fallbackText = ctx.textChannelId;
  useEffect(() => {
    if (!channels || (view !== 'community' && view !== 'operations')) return;
    retargetStaleChannel(new Set(channels.filter((c) => !c.archived).map((c) => c.id)), fallbackText);
  }, [channels, view, fallbackText]);

  // StrictMode replays effects on a surviving Dockview instance: re-bind, and unbind on unmount.
  useEffect(() => {
    const api = apiRef.current;
    if (api) bindDockviewApi(api);
    return () => { if (api) unbindDockviewApi(api); };
  }, [readyApi]);

  // Narrow: the active card fills the dock, following whichever panel becomes active. Wide again: the full layout.
  useEffect(() => {
    const api = readyApi;
    if (!api) return;
    if (!narrow) {
      if (api.hasMaximizedGroup()) api.exitMaximizedGroup();
      return;
    }
    const show = () => {
      const group = api.activeGroup ?? api.groups[0];
      if (group && !group.api.isMaximized()) group.api.maximize();
    };
    show();
    const sub = api.onDidActivePanelChange(show);
    return () => sub.dispose();
  }, [narrow, readyApi, key]);

  return (
    <div className="mu-workspace">
      {narrow && readyApi && <NarrowPanelPicker api={readyApi} />}
      <div className="mu-dock"><DockviewReact theme={CARDS} components={dockviewComponents} onReady={onReady} disableDnd /></div>
    </div>
  );
}
