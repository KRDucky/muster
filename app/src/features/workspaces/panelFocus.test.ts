import { describe, expect, it } from 'vitest';
import { focusInto, visualOrder, stepFrom } from './panelFocus';

describe('panel focus order', () => {
  it('goes column by column, top to bottom within each, even when splits do not line up', () => {
    const groups = [
      { id: 'right-bottom', top: 415, left: 1141 },
      { id: 'middle-top', top: 100, left: 441 },
      { id: 'left-bottom', top: 657, left: 0 },
      { id: 'right-top', top: 100, left: 1140 },
      { id: 'left-top', top: 100, left: 2 },
      { id: 'middle-bottom', top: 437, left: 440 },
    ];
    expect(visualOrder(groups, (g) => g).map((g) => g.id))
      .toEqual(['left-top', 'left-bottom', 'middle-top', 'middle-bottom', 'right-top', 'right-bottom']);
  });

  it('steps forward and back with wrap-around, starting at an end when nothing is focused', () => {
    const order = ['a', 'b', 'c'];
    expect(stepFrom(order, 'a', 1)).toBe('b');
    expect(stepFrom(order, 'c', 1)).toBe('a');
    expect(stepFrom(order, 'a', -1)).toBe('c');
    expect(stepFrom(order, undefined, 1)).toBe('a');
    expect(stepFrom(order, 'gone', -1)).toBe('c');
    expect(stepFrom([], 'a', 1)).toBeUndefined();
  });
});

describe('focusInto', () => {
  it('focuses the first usable control, skipping disabled and removed-from-tab-order ones', () => {
    const content = document.createElement('div');
    content.innerHTML = '<button disabled>off</button><span tabindex="-1">skip</span><a href="#x">link</a><button>later</button>';
    document.body.append(content);
    focusInto(content);
    expect(document.activeElement?.textContent).toBe('link');
    content.remove();
  });

  it('focuses the panel itself when it has no controls', () => {
    const content = document.createElement('div');
    content.textContent = 'All caught up';
    document.body.append(content);
    focusInto(content);
    expect(document.activeElement).toBe(content);
    expect(content.getAttribute('tabindex')).toBe('-1');
    content.remove();
  });
});
