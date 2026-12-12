import { useSyncExternalStore } from 'react';

/**
 * Narrow screens (phones, a narrow browser window) show one panel group at a time, filling the
 * dock, with a picker to switch.
 */
export const NARROW_QUERY = '(max-width: 719px)';

const subscribe = (onChange: () => void) => {
  const query = window.matchMedia(NARROW_QUERY);
  query.addEventListener('change', onChange);
  return () => query.removeEventListener('change', onChange);
};

export const useNarrow = () => useSyncExternalStore(subscribe, () => window.matchMedia(NARROW_QUERY).matches);
