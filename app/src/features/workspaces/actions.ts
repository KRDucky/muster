import type { DockviewApi } from 'dockview-react';
import type { ChannelType, Id } from '@/types/models';
import type { ModuleId, ModuleParams, ShellView } from '@/types/workspace';
import { services } from '@/services/container';
import { useShell, type PendingOpen } from '@/stores/shellStore';
import { addModulePanel } from './layout';
import { getModule } from './modules';
import { STREAM_SIDE } from './presets';
import { focusInto, visualOrder, stepFrom } from './panelFocus';
import { groupOfChannel } from '@/features/communities/groups';

/**
 * Imperative workspace actions used by panels, the palette and shortcuts.
 * WorkspaceHost registers the live Dockview API here; nothing else holds it.
 */
let current: DockviewApi | null = null;
export const bindDockviewApi = (api: DockviewApi) => { current = api; };
/** Only clears when `api` is still the bound one, so a late StrictMode cleanup never unbinds a newer dock. */
export const unbindDockviewApi = (api: DockviewApi) => { if (current === api) current = null; };
type GroupLike = { width: number; height: number; panels: readonly { api: { component: string } }[] };

/** The card things open in: the channel card, else the largest card that is not the channel list. */
export function contentGroup<G extends GroupLike>(groups: readonly G[]): G | undefined {
  const has = (g: G, component: string) => g.panels.some((p) => p.api.component === component);
  return groups.find((g) => has(g, 'channel'))
    ?? groups.filter((g) => !has(g, 'navigator')).sort((a, b) => b.width * b.height - a.width * a.height)[0];
}

const HOMES: Partial<Record<ModuleId, ShellView>> = {
  'direct-messages': 'home', friends: 'home', 'steam-friends': 'home',
  'voice-room': 'operations', 'transmit-targets': 'operations', operation: 'operations', objectives: 'operations',
  calendar: 'events', 'event-details': 'events', availability: 'events',
  'stream-player': 'streaming', 'stream-chat': 'streaming', viewers: 'streaming', broadcast: 'streaming',
};

/** The layout a module belongs to: where it opens when the current layout has no card for it. */
export const moduleHome = (module: ModuleId): ShellView => HOMES[module] ?? 'community';

/**
 * Where something opens. Cards have no tabs, so nothing may be stacked out of sight:
 * - a single-instance panel already on screen is shown (and pointed at the new params);
 * - on the module's own layout (moduleHome) it replaces the content card;
 * - anywhere else the shell switches to the module's layout and opens it there, as Guilded does:
 *   other layouts' cards are never taken over.
 */
export function routeOpen(view: ShellView, module: ModuleId, on: { existing: boolean; content: boolean }): 'existing' | 'content' | { view: ShellView } {
  if (on.existing) return 'existing';
  // A call opens in whatever layout you are on (decision 8).
  const target = module === 'call' ? view : moduleHome(module);
  return view === target && on.content ? 'content' : { view: target };
}

/** Which card shows a channel of a given type, per layout. Community shows every type in its channel card. */
const CHANNEL_CARDS: Partial<Record<ShellView, Partial<Record<ChannelType, ModuleId>>>> = {
  operations: { text: 'channel', voice: 'voice-room' },
  events: { calendar: 'calendar' },
  streaming: { stream: 'stream-player' },
};

const existingPanel = (api: DockviewApi, module: ModuleId) => (getModule(module).multiInstance ? undefined : api.panels.find((p) => p.api.component === module));

/** Puts a module in the view's content card, replacing what was there. */
function showInView(api: DockviewApi, module: ModuleId, params: ModuleParams) {
  const existing = existingPanel(api, module);
  if (existing) {
    if (Object.keys(params).length) existing.api.updateParameters(params);
    existing.api.setActive();
    return existing;
  }
  const group = contentGroup(api.groups);
  if (!group) return addModulePanel(api, module, params);
  const before = [...group.panels];
  const panel = addModulePanel(api, module, params, { referenceGroup: group, direction: 'within' });
  before.filter((p) => p !== panel).forEach((p) => p.api.close());
  return panel;
}

/** Puts `module` in the card now holding any of `among` (e.g. the stream's side card), replacing it; elsewhere it opens as usual. */
export function replaceCard(module: ModuleId, among: readonly ModuleId[]) {
  const api = current;
  if (!api) return;
  if (!api.groups.some((g) => g.panels.some((p) => among.includes(p.api.component as ModuleId)))) { openModule(module); return; }
  placeAmong(api, module, among);
}

function placeAmong(api: DockviewApi, module: ModuleId, among: readonly ModuleId[]) {
  const group = api.groups.find((g) => g.panels.some((p) => among.includes(p.api.component as ModuleId)))!;
  const already = group.panels.find((p) => p.api.component === module);
  if (already) { already.api.setActive(); return already; }
  const before = [...group.panels];
  const panel = addModulePanel(api, module, {}, { referenceGroup: group, direction: 'within' });
  before.filter((p) => p !== panel).forEach((p) => p.api.close());
  return panel;
}

const sideCards = (module: ModuleId): readonly ModuleId[] | undefined => ((STREAM_SIDE as readonly ModuleId[]).includes(module) ? STREAM_SIDE : undefined);

/** Opens what was queued for a view, once that view has been built (WorkspaceHost). */
export function applyPending(api: DockviewApi, open: PendingOpen) {
  const among = sideCards(open.module);
  if (among && api.groups.some((g) => g.panels.some((p) => among.includes(p.api.component as ModuleId)))) return placeAmong(api, open.module, among);
  return showInView(api, open.module, open.params);
}

export function openModule(module: ModuleId, params: ModuleParams = {}) {
  const api = current;
  if (!api) return;
  const route = routeOpen(useShell.getState().view, module, { existing: !!existingPanel(api, module), content: !!contentGroup(api.groups) });
  if (typeof route === 'object') { useShell.getState().openIn(route.view, { module, params }); return; }
  return showInView(api, module, params);
}

/**
 * Shows a channel where the current layout shows that type (CHANNEL_CARDS): reuses the card already
 * showing it, else retargets that card. A layout with no card for the type sends it to Community.
 */
export async function openChannel(channelId: Id) {
  if (!current) {
    console.error('[Muster] Dockview API is not initialized');
    return;
  }
  const channel = await services().communities.getChannel(channelId);
  void services().communities.markRead(channelId);
  // Direct messages live on Home, as in Guilded.
  if (channel.type === 'dm' || channel.type === 'group-dm') { openConversation(channelId); return; }
  if (channel.type === 'text' && channel.communityId) useShell.getState().rememberText(channel.communityId, channelId);
  // The navigator follows to the channel's game group (search, links and notifications land here).
  if (channel.communityId) useShell.getState().rememberGroup(channel.communityId, groupOfChannel(channel));
  // The dock may have been replaced while the channel loaded: use the one bound now.
  const api = current;
  if (!api) return;
  const view = useShell.getState().view;
  const card = view === 'community' ? 'channel' : CHANNEL_CARDS[view]?.[channel.type];
  const cards = card ? api.panels.filter((p) => p.api.component === card) : [];
  const existing = cards.find((p) => (p.params as ModuleParams | undefined)?.channelId === channelId);
  if (existing) { existing.api.setActive(); return; }
  const target = cards.find((p) => p.api.isActive) ?? cards[0];
  if (target) { target.api.updateParameters({ channelId }); target.api.setTitle(channel.name); target.api.setActive(); return; }
  if (view === 'community') openModule('channel', { channelId });
  else useShell.getState().openIn('community', { module: 'channel', params: { channelId } });
}

/** A channel card showing a channel that was archived or deleted moves to `fallback` (no rebuild). */
export function retargetStaleChannel(liveIds: ReadonlySet<Id>, fallback: Id | null) {
  const api = current;
  if (!api || !fallback) return;
  for (const p of api.panels) {
    const id = (p.params as ModuleParams | undefined)?.channelId;
    if (p.api.component === 'channel' && id && !liveIds.has(id)) p.api.updateParameters({ channelId: fallback });
  }
}

/** Shows a conversation in the Direct messages card, on Home (Guilded's place for DMs). */
export function openConversation(channelId: Id) {
  const api = current;
  if (!api) return;
  const panel = api.panels.find((p) => p.api.component === 'direct-messages');
  if (panel) { panel.api.updateParameters({ channelId }); panel.api.setActive(); return; }
  openModule('direct-messages', { channelId });
}

/**
 * Shows one area's forum board (a game group's, or the community-wide one as the base group `<community>#community`):
 * the open board is pointed at it (there is one board panel), else one opens.
 */
export function openForumBoard(communityId: Id, groupId: Id) {
  const api = current;
  if (!api) return;
  const params = { communityScope: communityId, groupScope: groupId };
  const panel = api.panels.find((p) => p.api.component === 'forum-board');
  if (panel) { panel.api.updateParameters(params); panel.api.setActive(); return; }
  openModule('forum-board', params);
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
