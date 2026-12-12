import type { DockviewApi } from 'dockview';
import type { Id } from '@/types/models';
import type { ModuleId, ModuleParams } from '@/types/workspace';
import { services } from '@/services/container';
import { useShell } from '@/stores/shellStore';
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

/**
 * Shows a channel in the channel card: reuses the card already showing it, else retargets the
 * channel card. Panels have no tabs, so a second channel panel would be invisible; one opens only
 * when the view has no channel card.
 */
export async function openChannel(channelId: Id) {
  const api = current;
  if (!api) {
    console.error('[Muster] Dockview API is not initialized');
    return;
  }
  const channel = await services().communities.getChannel(channelId);
  void services().communities.markRead(channelId);
  if (channel.type === 'text' && channel.communityId) useShell.getState().rememberText(channel.communityId, channelId);
  const existing = api.panels.find((p) => p.api.component === 'channel' && (p.params as ModuleParams | undefined)?.channelId === channelId);
  if (existing) { existing.api.setActive(); return; }
  const target = api.panels.find((p) => p.api.component === 'channel' && p.api.isActive) ?? api.panels.find((p) => p.api.component === 'channel');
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
