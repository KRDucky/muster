import { describe, expect, it } from 'vitest';
import { reorderPositions } from './reorder';

describe('reorderPositions', () => {
  it('moves an item and numbers every sibling by its new index', () => {
    expect(reorderPositions(['a', 'b', 'c'], 2, 0)).toEqual([{ id: 'c', position: 0 }, { id: 'a', position: 1 }, { id: 'b', position: 2 }]);
    expect(reorderPositions(['a', 'b', 'c'], 0, 1)).toEqual([{ id: 'b', position: 0 }, { id: 'a', position: 1 }, { id: 'c', position: 2 }]);
  });

  it('keeps the order when an item moves onto itself', () => {
    expect(reorderPositions(['a', 'b', 'c'], 0, 0)).toEqual([{ id: 'a', position: 0 }, { id: 'b', position: 1 }, { id: 'c', position: 2 }]);
  });
});
