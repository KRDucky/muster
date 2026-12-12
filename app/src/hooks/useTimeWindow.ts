import { useEffect, useState } from 'react';

const hourWindow = (days: number) => {
  const now = new Date();
  now.setMinutes(0, 0, 0);
  return { from: now.toISOString(), to: new Date(now.getTime() + days * 864e5).toISOString() };
};

/**
 * From the start of this hour to `days` later, moving on each hour while the page stays open:
 * a window fixed when the page mounted would keep showing events that have passed.
 */
export function useHourWindow(days: number) {
  const [range, setRange] = useState(() => hourWindow(days));
  useEffect(() => {
    const tick = setInterval(() => {
      const next = hourWindow(days);
      setRange((r) => (r.from === next.from && r.to === next.to ? r : next));
    }, 60_000);
    return () => clearInterval(tick);
  }, [days]);
  return range;
}
