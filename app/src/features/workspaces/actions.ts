import type { DockviewApi } from 'dockview';
import type { Id } from '@/types/models';
import type { ModuleId, ModuleParams } from '@/types/workspace';
import { services } from '@/services/container';
import { addModulePanel } from './layout';
import { focusInto, visualOrder, stepFrom } from './panelFocus';

/**
 * Imperative workspace actions used by panels, the palette and shortcuts.
 * WorkspaceHost registers the live Dockview API here; nothing else holds it.
 */
let current: DockviewApi | null = null;
export const bindDockviewApi = (api: DockviewApi) => { current = api; };
/** Only clears when `api` is still the bound one, so a late StrictMode cleanup never unbinds a newer dock. */
export const unbindDockviewApi = (api: DockviewApi) => { if (current === api) current = null; };
export const getDockviewApi = () => current;

export function openModule(module: ModuleId, params: ModuleParams = {}) {
  if (!current) return;
  const active = current.activePanel;
  return addModulePanel(current, module, params, active ? { referencePanel: active.id, direction: 'within' } : undefined);
}

/** Reuses an open tab for that channel, else retargets the active channel tab, else opens a new tab. */
export async function openChannel(channelId: Id, opts: { newTab?: boolean } = {}) {
  const api = current;
  if (!api) {
    console.error('[Muster] Dockview API is not initialized');
    return;
  }
  const channel = await services().communities.getChannel(channelId);
  void services().communities.markRead(channelId);
  const existing = api.panels.find((p) => p.api.component === 'channel' && (p.params as ModuleParams | undefined)?.channelId === channelId);
  if (existing) { existing.api.setActive(); return; }
  const target = !opts.newTab ? api.panels.find((p) => p.api.component === 'channel' && p.api.isActive) ?? api.panels.find((p) => p.api.component === 'channel') : undefined;
  if (target) { target.api.updateParameters({ channelId }); target.api.setTitle(channel.name); target.api.setActive(); return; }
  openModule('channel', { channelId });
}

/** Shows a conversation in the open Direct messages panel, or opens one. */
export function openConversation(channelId: Id) {
  const api = current;
  if (!api) return;
  const panel = api.panels.find((p) => p.api.component === 'direct-messages');
  if (panel) { panel.api.updateParameters({ channelId }); panel.api.setActive(); return; }
  openModule('direct-messages', { channelId });
}

/** Shows a community's forums board: the open board is pointed at it (there is one board panel), else one opens. */
export function openForumBoard(communityId: Id) {
  const api = current;
  if (!api) return;
  const panel = api.panels.find((p) => p.api.component === 'forum-board');
  if (panel) { panel.api.updateParameters({ communityScope: communityId }); panel.api.setActive(); return; }
  openModule('forum-board', { communityScope: communityId });
}

/** Keyboard alternative to drag-and-drop: move the active panel to a neighbouring group. */
export function moveActivePanel(direction: 'left' | 'right' | 'above' | 'below') {
  const api = current;
  const panel = api?.activePanel;
  if (!api || !panel) return;
  const r = panel.group.element.getBoundingClientRect();
  const candidates = api.groups.filter((g) => g !== panel.group).map((g) => ({ g, r: g.element.getBoundingClientRect() }));
  const pick = candidates.filter(({ r: o }) => (direction === 'left' ? o.right <= r.left + 1 : direction === 'right' ? o.left >= r.right - 1 : direction === 'above' ? o.bottom <= r.top + 1 : o.top >= r.bottom - 1))
    .sort((a, b) => Math.hypot(a.r.x - r.x, a.r.y - r.y) - Math.hypot(b.r.x - r.x, b.r.y - r.y))[0];
  if (pick) panel.api.moveTo({ group: pick.g });
  else panel.api.moveTo({ group: panel.group, position: direction === 'above' ? 'top' : direction === 'below' ? 'bottom' : direction }); // split off at the edge
}

/** Keyboard focus to the next (or previous) panel group in reading order, into its active panel. */
export function focusPanelGroup(step: 1 | -1) {
  const api = current;
  if (!api) return;
  const order = visualOrder(api.groups.filter((g) => g.activePanel), (g) => g.element.getBoundingClientRect());
  const focused = order.find((g) => g.element.contains(document.activeElement));
  const target = stepFrom(order, focused ?? api.activeGroup, step);
  const panel = target?.activePanel;
  if (!target || !panel) return;
  panel.api.setActive();
  const content = target.element.querySelector<HTMLElement>('.dv-content-container') ?? target.element;
  focusInto(content);
}
