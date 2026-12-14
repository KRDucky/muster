import type { Page } from '../types';

/**
 * Calls that name no item ask every signed-in server (design 2026-12-11 §2). A server that
 * fails is left out and reported, so the screen can say so; the call fails only when all did.
 */
export async function acrossServers<T>(
  origins: string[],
  load: (origin: string) => Promise<T[]>,
  report: (failed: string[]) => void,
): Promise<T[]> {
  const results = await Promise.allSettled(origins.map(load));
  const failed = origins.filter((_, i) => results[i]?.status === 'rejected');
  report(failed);
  const firstError = results.find((r): r is PromiseRejectedResult => r.status === 'rejected');
  if (origins.length && failed.length === origins.length && firstError) throw firstError.reason;
  return results.flatMap((r) => (r.status === 'fulfilled' ? r.value : []));
}

/**
 * Every page of a paginated list, up to `maxPages`, so one server can't make the client fetch without end.
 * A list cut short at the bound is logged, so a missing item can be traced to it.
 */
export async function readAllPages<T>(load: (cursor: string | null) => Promise<Page<T>>, maxPages = 20): Promise<T[]> {
  const items: T[] = [];
  let cursor: string | null = null;
  for (let pages = 0; pages < maxPages; pages++) {
    // Each page needs the previous page's cursor.
    // oxlint-disable-next-line no-await-in-loop
    const page: Page<T> = await load(cursor);
    items.push(...page.items);
    if (!page.nextCursor) return items;
    cursor = page.nextCursor;
  }
  console.warn(`List cut short at ${maxPages} pages (${items.length} items); the server has more.`);
  return items;
}
