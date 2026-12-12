import { describe, expect, it } from 'vitest';
import { formatDateTime } from './dates';

describe('formatDateTime', () => {
  it('formats a moment and refuses what is not one', () => {
    expect(formatDateTime('2026-12-12T10:00:00Z')).toBe(new Date('2026-12-12T10:00:00Z').toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }));
    expect(formatDateTime('soon')).toBe('—');
  });
});
