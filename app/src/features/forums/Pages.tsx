import { Button } from '@/components/ui/primitives';

/** Posts on a page of a topic, as the server pages them. */
export const POSTS_PER_PAGE = 20;

/** Which page numbers a pager shows: the first, the last, the current and its neighbours, `…` for each gap. */
export function pageList(current: number, count: number): (number | '…')[] {
  const keep = [...new Set([1, current - 1, current, current + 1, count])].filter((n) => n >= 1 && n <= count).sort((a, b) => a - b);
  return keep.flatMap((n, i) => (i > 0 && n - keep[i - 1]! > 1 ? ['…' as const, n] : [n]));
}

/** Numbered pages with Next, as classic forums page their lists. Nothing when there is one page. */
export function Pager({ page, count, onPage }: { page: number; count: number; onPage: (page: number) => void }) {
  if (count <= 1) return null;
  return (
    <nav aria-label="Pages" className="mu-pages">
      {pageList(page, count).map((n, i) => n === '…'
        ? <span key={`gap${i}`} aria-hidden>…</span>
        : <button key={n} type="button" className="mu-page" aria-label={`Page ${n}`} aria-current={n === page ? 'page' : undefined} onClick={() => onPage(n)}>{n}</button>)}
      {page < count && <Button variant="ghost" aria-label="Next page" onClick={() => onPage(page + 1)}>Next ›</Button>}
    </nav>
  );
}
