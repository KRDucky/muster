import { describe, expect, it } from 'vitest';
import { withoutMaximized } from './narrow';

describe('withoutMaximized', () => {
  it('drops the maximized group from a saved layout and keeps everything else', () => {
    const layout = { grid: { root: { type: 'branch' }, width: 390, maximizedNode: { location: [1, 0] } }, panels: { a: {} }, activeGroup: '3' };
    expect(withoutMaximized(layout)).toEqual({ grid: { root: { type: 'branch' }, width: 390 }, panels: { a: {} }, activeGroup: '3' });
    expect(layout.grid.maximizedNode).toBeDefined(); // the live layout object is not changed
  });

  it('returns layouts without one unchanged', () => {
    const layout = { grid: { root: {} }, panels: {} };
    expect(withoutMaximized(layout)).toBe(layout);
  });
});
