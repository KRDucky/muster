import { afterEach, describe, expect, it } from 'vitest';
import { Editor } from '@tiptap/core';
import { documentExtensions } from './editorExtensions';

/** Tiptap 3 + @tiptap/markdown: what goes in as Markdown comes back out without losing structure. */
let editor: Editor | null = null;
afterEach(() => { editor?.destroy(); editor = null; });

const roundTrip = (markdown: string) => {
  editor = new Editor({ extensions: documentExtensions(), content: markdown, contentType: 'markdown' });
  return editor.getMarkdown();
};

describe('document Markdown round-trip', () => {
  it('keeps headings, emphasis, lists and code', () => {
    const out = roundTrip('# Comms\n\nUse **short** and *clear* calls.\n\n- Bind PTT\n- Keep it brief\n\n```\nCONTACT bearing\n```');
    expect(out).toContain('# Comms');
    expect(out).toContain('**short**');
    expect(out).toMatch(/[*_]clear[*_]/);
    expect(out).toMatch(/^[-*] Bind PTT$/m);
    expect(out).toContain('CONTACT bearing');
  });

  it('keeps internal doc: links and external links', () => {
    const out = roundTrip('Read [Comms Discipline](doc:comms) and [the wiki](https://example.org).');
    expect(out).toContain('[Comms Discipline](doc:comms)');
    expect(out).toContain('[the wiki](https://example.org)');
  });

  it('keeps GFM tables and images', () => {
    const out = roundTrip('| Net | Who |\n| --- | --- |\n| Command | Leads |\n\n![map](https://example.org/map.png)');
    expect(out).toMatch(/\|\s*Net\s*\|\s*Who\s*\|/);
    expect(out).toMatch(/\|\s*Command\s*\|\s*Leads\s*\|/);
    expect(out).toContain('![map](https://example.org/map.png)');
  });

  it('is stable: a second round-trip changes nothing', () => {
    const once = roundTrip('## Nets\n\n1. Command\n2. Squad\n\n> Keep traffic short.');
    editor?.destroy();
    expect(roundTrip(once)).toBe(once);
  });
});
