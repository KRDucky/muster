import { CalendarDays, Crosshair, MessagesSquare, Radio, type LucideIcon } from 'lucide-react';
import type { Channel, Id } from '@/types/models';
import type { ModuleId, PresetColumn, PresetContext, PresetGroup, PresetId, ShellView, WorkspacePreset } from '@/types/workspace';

/** Talking to a real server (VITE_API_MODE=http) rather than the built-in sample data. */
export const liveMode = () => import.meta.env.VITE_API_MODE === 'http';

/** Modules that only have sample data: no server backs them yet, so a live client never shows them as real. */
export const MOCK_ONLY: ReadonlySet<ModuleId> = new Set<ModuleId>(['operation', 'objectives', 'friends', 'steam-friends', 'active-voice', 'live-now', 'viewers', 'broadcast']);
export const isShown = (module: ModuleId, live: boolean) => !(live && MOCK_ONLY.has(module));
/** Streaming's side card shows one of these: they take its place, never the player's. */
export const STREAM_SIDE = ['stream-chat', 'viewers', 'broadcast'] as const satisfies readonly ModuleId[];

/** The preset tabs in the top bar, in order. Home is not a tab: it is reached from the rail. */
export const PRESET_TABS: { id: PresetId; name: string; icon: LucideIcon }[] = [
  { id: 'community', name: 'Community', icon: MessagesSquare },
  { id: 'operations', name: 'Operations', icon: Crosshair },
  { id: 'events', name: 'Events', icon: CalendarDays },
  { id: 'streaming', name: 'Streaming', icon: Radio },
];

export const isPresetId = (v: unknown): v is PresetId => PRESET_TABS.some((t) => t.id === v);

type Card = PresetGroup | null;
const pcard = (size: number, module: ModuleId, params?: PresetGroup['panels'][number]['params']): PresetGroup => ({ size, panels: [{ module, ...(params ? { params } : {}) }] });
/** A column of cards; cards with nothing to show are left out, and so is a column left empty. */
const column = (size: number, ...cards: Card[]): PresetColumn | null => {
  const groups = cards.filter((c): c is PresetGroup => c !== null);
  return groups.length ? { size, groups } : null;
};

/**
 * The layout for a view: one panel per card, never tabs. Cards that need a channel the community
 * does not have are omitted rather than shown empty.
 */
export function buildPreset(view: ShellView, ctx: PresetContext): WorkspacePreset {
  const card = (size: number, module: ModuleId, params?: PresetGroup['panels'][number]['params']): Card => (isShown(module, !!ctx.live) ? pcard(size, module, params) : null);
  const text = ctx.textChannelId ? card(1, 'channel', { channelId: ctx.textChannelId }) : null;
  const voice = ctx.voiceChannelId ? card(1, 'voice-room', { channelId: ctx.voiceChannelId }) : null;
  const navigator = column(0.62, card(1, 'navigator'));
  const columns: (PresetColumn | null)[] = {
    home: [column(1.6, card(1, 'direct-messages')), column(1, card(1, 'home-overview'), card(0.8, 'friends'))],
    community: [navigator, column(1.9, text), column(0.7, card(1, 'members'))],
    operations: [navigator, column(1.5, voice, text && { ...text, size: 1.2 }), column(0.9, card(1, 'transmit-targets'), card(1, 'operation'), card(1, 'objectives'))],
    events: [navigator, column(1.6, card(1, 'calendar')), column(1, card(1, 'event-details'), card(1, 'availability'))],
    streaming: [column(2, card(1, 'stream-player')), column(0.8, card(1, 'stream-chat'))],
  }[view];
  const tab = PRESET_TABS.find((t) => t.id === view);
  return { id: view, name: tab?.name ?? 'Home', icon: tab?.icon ?? MessagesSquare, columns: columns.filter((c): c is PresetColumn => c !== null) };
}

/** The text and voice channel a community's presets open: the last text channel used, else the first of each. */
export function presetContext(channels: Channel[], lastTextChannelId?: Id | null, live = false): PresetContext {
  const open = channels.filter((c) => !c.archived);
  const last = open.find((c) => c.id === lastTextChannelId && c.type === 'text');
  return {
    textChannelId: (last ?? open.find((c) => c.type === 'text'))?.id ?? null,
    voiceChannelId: open.find((c) => c.type === 'voice')?.id ?? null,
    live,
  };
}

/**
 * Identifies a built layout: the dock is rebuilt only when this changes. That is the view, the
 * community, a rebuild request, and (for views built around channels) whether the channels have
 * loaded, whether there is a text channel and which voice channel. Other channel-list changes,
 * or opening another channel, leave the cards alone; a channel card left on a channel that went
 * away is moved by `retargetStaleChannel` instead.
 */
export function layoutKey(view: ShellView, community: Id, channels: Channel[] | undefined, ctx: PresetContext, nonce: number): string {
  // Only Community and Operations have cards built from channels.
  const shape = view === 'home' ? 'home'
    : view === 'events' || view === 'streaming' ? `${view}:${community}`
    : `${view}:${community}:${channels ? 1 : 0}:${ctx.textChannelId ? 1 : 0}:${ctx.voiceChannelId ?? ''}`;
  return `${shape}#${nonce}`;
}
