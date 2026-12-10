/**
 * Keyboard navigation between panel groups (WCAG 2.1.1: everything reachable without a mouse).
 * Groups are visited column by column, left to right, and top to bottom within a column:
 * workspaces are built from columns whose splits need not line up across columns.
 */

export interface Box { top: number; left: number }

/** Groups whose left edges are within this many pixels count as one column, so a border's width does not reorder them. */
const COLUMN_TOLERANCE = 8;

export function visualOrder<T>(items: readonly T[], box: (item: T) => Box): T[] {
  return items.toSorted((a, b) => {
    const [ra, rb] = [box(a), box(b)];
    if (Math.abs(ra.left - rb.left) > COLUMN_TOLERANCE) return ra.left - rb.left;
    return ra.top - rb.top;
  });
}

/** The item `step` places after `current` in `order`, wrapping; the first (or last) when `current` is not in it. */
export function stepFrom<T>(order: readonly T[], current: T | undefined, step: 1 | -1): T | undefined {
  if (!order.length) return undefined;
  const index = current === undefined ? -1 : order.indexOf(current);
  if (index < 0) return step === 1 ? order[0] : order.at(-1);
  return order[(index + step + order.length) % order.length];
}

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** Moves focus into a panel's content: its first focusable control, else the content itself. */
export function focusInto(content: HTMLElement): void {
  const target = content.querySelector<HTMLElement>(FOCUSABLE);
  if (target) { target.focus(); return; }
  if (!content.hasAttribute('tabindex')) content.setAttribute('tabindex', '-1');
  content.focus();
}
