import { useSyncExternalStore } from 'react';

/**
 * Narrow screens (phones, a narrow browser window) show one panel group at a time, filling the
 * dock, with a picker to switch. The saved layout is left as it is, so a wider screen gets it back.
 */
export const NARROW_QUERY = '(max-width: 719px)';

const subscribe = (onChange: () => void) => {
  const query = window.matchMedia(NARROW_QUERY);
  query.addEventListener('change', onChange);
  return () => query.removeEventListener('change', onChange);
};

export const useNarrow = () => useSyncExternalStore(subscribe, () => window.matchMedia(NARROW_QUERY).matches);

/** A layout as saved, minus the maximized group narrow mode adds: that is a view of the layout, not part of it. */
export function withoutMaximized<L>(layout: L): L {
  const grid = (layout as { grid?: Record<string, unknown> }).grid;
  if (!grid || !('maximizedNode' in grid)) return layout;
  const { maximizedNode: _, ...rest } = grid;
  return { ...layout, grid: rest };
}
