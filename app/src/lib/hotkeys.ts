/** Hotkey parsing, matching and conflict detection. Native global registration lives in the DesktopBridge. */

export interface KeyLike { key: string; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean }

const MODIFIER_KEYS = new Set(['Control', 'Shift', 'Alt', 'Meta']);
const KEY_NAMES: Record<string, string> = { ' ': 'Space', ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right', Escape: 'Esc' };

/** Turns a keydown into "Ctrl+Shift+K". Returns null while only modifiers are held. */
export function hotkeyFromEvent(e: KeyLike): string | null {
  if (MODIFIER_KEYS.has(e.key)) return null;
  const key = KEY_NAMES[e.key] ?? (e.key.length === 1 ? e.key.toUpperCase() : e.key);
  return [e.ctrlKey || e.metaKey ? 'Ctrl' : '', e.altKey ? 'Alt' : '', e.shiftKey ? 'Shift' : '', key].filter(Boolean).join('+');
}

export const normalizeHotkey = (combo: string) => {
  const parts = combo.split('+').map((p) => p.trim()).filter(Boolean);
  const key = parts.pop() ?? '';
  const mods = new Set(parts.map((p) => p.toLowerCase()));
  return [mods.has('ctrl') ? 'Ctrl' : '', mods.has('alt') ? 'Alt' : '', mods.has('shift') ? 'Shift' : '', key.length === 1 ? key.toUpperCase() : key].filter(Boolean).join('+');
};

export function matchesHotkey(e: KeyLike, combo: string): boolean {
  const pressed = hotkeyFromEvent(e);
  return pressed !== null && pressed === normalizeHotkey(combo);
}

/** Every hotkey used by more than one binding, with the labels that share it. */
export function findHotkeyConflicts(bindings: { label: string; hotkey: string }[]): Map<string, string[]> {
  const byKey = new Map<string, string[]>();
  for (const b of bindings) {
    if (!b.hotkey) continue;
    const k = normalizeHotkey(b.hotkey);
    byKey.set(k, [...(byKey.get(k) ?? []), b.label]);
  }
  return new Map([...byKey].filter(([, labels]) => labels.length > 1));
}
