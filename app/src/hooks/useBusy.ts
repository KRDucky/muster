import { useCallback, useRef, useState } from 'react';

/**
 * Runs one piece of work at a time (a submit, a delete). The latch is a ref, so a second click or
 * Enter that lands before React renders the busy state is still ignored; `busy` is for the screen.
 * Ignored calls resolve to `undefined`.
 */
export function useBusy() {
  const running = useRef(false);
  const [busy, setBusy] = useState(false);
  const run = useCallback(async <T>(work: () => Promise<T>): Promise<T | undefined> => {
    if (running.current) return undefined;
    running.current = true;
    setBusy(true);
    try {
      return await work();
    } finally {
      running.current = false;
      setBusy(false);
    }
  }, []);
  return { busy, run };
}
