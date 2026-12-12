import type { Id } from '@/types/models';

/** Moves `ids[from]` to index `to`, and gives every sibling its new index as its position. */
export function reorderPositions(ids: Id[], from: number, to: number): { id: Id; position: number }[] {
  const next = [...ids];
  const [moved] = next.splice(from, 1);
  if (moved !== undefined) next.splice(to, 0, moved);
  return next.map((id, position) => ({ id, position }));
}
