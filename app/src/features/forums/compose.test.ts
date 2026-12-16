import { describe, expect, it } from 'vitest';
import { applyFormat } from './compose';

describe('applyFormat link', () => {
  it('keeps a selection with ] or a line break from breaking the link', () => {
    const value = 'see [a] b\nc';
    const { value: out } = applyFormat(value, 4, value.length, 'link');
    expect(out).toBe('see [\\[a\\] b c](url)');
  });

  it('escapes a backslash too, so one before ] cannot undo its escape', () => {
    const value = 'a\\]b';
    expect(applyFormat(value, 0, value.length, 'link').value).toBe('[a\\\\\\]b](url)');
  });
});
