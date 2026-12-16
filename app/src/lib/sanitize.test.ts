import { describe, expect, it } from 'vitest';
import { FORUM_POST, sanitize } from './sanitize';
import { renderMessage } from '@/features/messaging/markup';

const link = (html: string) => {
  const box = document.createElement('div');
  box.innerHTML = html;
  return box.querySelector('a');
};

describe('sanitize', () => {
  it('opens every link in a new tab without handing it the app window', () => {
    const a = link(sanitize('<a href="https://evil.example" target="_self" rel="opener">x</a>'));
    expect(a?.getAttribute('target')).toBe('_blank');
    expect(a?.getAttribute('rel')).toBe('noopener noreferrer');
  });

  it('treats links inside SVG the same way', () => {
    const box = document.createElement('div');
    box.innerHTML = sanitize('<svg><a href="https://evil.example"><text>x</text></a></svg>');
    const a = box.querySelector('svg a');
    expect(a?.getAttribute('target')).toBe('_blank');
    expect(a?.getAttribute('rel')).toBe('noopener noreferrer');
  });

  it('applies to message links too', () => {
    const a = link(renderMessage('[docs](https://a.example)', 'markdown', { meHandle: 'me', emotes: new Map() }));
    expect(a?.getAttribute('target')).toBe('_blank');
    expect(a?.getAttribute('rel')).toBe('noopener noreferrer');
  });

  // Structural: the hook only covers renderers that go through this module.
  it('is the only way the app reaches DOMPurify', () => {
    const files = import.meta.glob('/src/**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
    const direct = Object.entries(files).filter(([path, src]) => !path.endsWith('/lib/sanitize.ts') && !path.includes('.test.') && /from 'dompurify'/.test(src)).map(([path]) => path);
    expect(direct).toEqual([]);
  });
});

describe('forum post allowlist', () => {
  it('keeps details and summary, and the quote and spoiler markup, but drops event handlers', () => {
    const box = Object.assign(document.createElement('div'), { innerHTML: sanitize(
      '<details onclick="x()" open><summary onmouseover="y()">Logs</summary><p>a</p></details>'
      + '<blockquote class="mu-quote" data-post="3" onclick="z()"><div class="mu-quote-head">A wrote:</div></blockquote>'
      + '<span class="mu-spoiler" tabindex="0" style="color:red">s</span><img src="x" onerror="w()">',
      FORUM_POST,
    ) });
    expect(box.querySelector('details > summary')?.textContent).toBe('Logs');
    expect(box.querySelector('blockquote.mu-quote')?.getAttribute('data-post')).toBe('3');
    expect(box.querySelector('span.mu-spoiler')?.getAttribute('tabindex')).toBe('0');
    expect(box.querySelector('[onclick], [onmouseover], [onerror], [style], img')).toBeNull();
  });
});
