import { describe, expect, it } from 'vitest';
import { mentionsMe, quoteFor, renderMessage } from './markup';

const O7 = 'data:image/png;base64,AAAA';
const opts = { meHandle: 'kestrel', emotes: new Map([['o7', O7]]) };

describe('message markup', () => {
  it('renders markdown, mentions and emotes', () => {
    const html = renderMessage('**hi** @Kestrel :o7: :nope:', 'markdown', opts);
    expect(html).toContain('<strong>hi</strong>');
    expect(html).toContain('class="mu-mention"');
    expect(html).toContain('class="mu-emote"');
    expect(html).toContain(':nope:');
  });

  it("shows a community emote as its picture, named for screen readers", () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('**:o7:** done', 'markdown', opts);
    const img = box.querySelector('strong img.mu-emote');
    expect(img?.getAttribute('src')).toBe(O7);
    expect(img?.getAttribute('alt')).toBe(':o7:');
  });

  it('leaves emote names inside links and code alone', () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('[see](https://example.com/:o7:) `:o7:`', 'markdown', opts);
    expect(box.querySelector('a')?.getAttribute('href')).toBe('https://example.com/:o7:');
    expect(box.querySelector('code')?.textContent).toBe(':o7:');
    expect(box.querySelectorAll('img')).toHaveLength(0);
  });
  it('renders BBCode', () => { expect(renderMessage('[b]bold[/b]', 'bbcode', opts)).toMatch(/<(b|strong)>bold<\/(b|strong)>/); });
  it('renders semantic BBCode formatting', () => {
    expect(renderMessage('[b]bold[/b]', 'bbcode', opts)).toBe('<strong>bold</strong>');
    expect(renderMessage('[i]italic[/i]', 'bbcode', opts)).toBe('<em>italic</em>');
    expect(renderMessage('[u]underline[/u]', 'bbcode', opts)).toBe('<u>underline</u>');
    expect(renderMessage('[s]strike[/s]', 'bbcode', opts)).toBe('<s>strike</s>');
    expect(renderMessage('[code]code[/code]', 'bbcode', opts)).toBe('<code>code</code>');
  });

  it('renders nested BBCode formatting', () => {
    expect(renderMessage('[b][i]text[/i][/b]', 'bbcode', opts))
      .toBe('<strong><em>text</em></strong>');
  });

  it('never passes through raw HTML or scripts', () => {
    expect(renderMessage('<img src=x onerror=alert(1)>', 'markdown', opts)).not.toContain('<img');
    expect(renderMessage('[url=javascript:alert(1)]x[/url]', 'bbcode', opts)).not.toContain('javascript:');
  });
  it('leaves a mention inside a link title alone: the link still works', () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('[docs](https://a.example "ask @bob")', 'markdown', opts);
    const a = box.querySelector('a');
    expect(a?.getAttribute('href')).toBe('https://a.example');
    expect(a?.getAttribute('title')).toBe('ask @bob');
    expect(a?.textContent).toBe('docs');
    expect(box.querySelector('.mu-mention')).toBeNull();
  });

  it('does not highlight a mention inside inline code', () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('`ping @bob`', 'markdown', opts);
    expect(box.querySelector('code')?.textContent).toBe('ping @bob');
    expect(box.querySelector('.mu-mention')).toBeNull();
  });

  it('still highlights a mention in plain text, and marks mine', () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('hi @bob and @Kestrel', 'markdown', { ...opts, emotes: new Map() });
    expect([...box.querySelectorAll('.mu-mention')].map((m) => [m.textContent, m.getAttribute('data-me')])).toEqual([['@bob', 'false'], ['@Kestrel', 'true']]);
  });

  it('marks a mention as mine whatever the case of my handle', () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('hi @kestrel', 'markdown', { meHandle: 'Kestrel', emotes: new Map() });
    expect(box.querySelector('.mu-mention')?.getAttribute('data-me')).toBe('true');
  });

  it('needs a space or the start of the message before a mention, also right after formatting', () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('**hi**@bob', 'markdown', { ...opts, emotes: new Map() });
    expect(box.querySelector('.mu-mention')).toBeNull();
    box.innerHTML = renderMessage('**@bob** and _hi_ @ash', 'markdown', { ...opts, emotes: new Map() });
    expect([...box.querySelectorAll('.mu-mention')].map((m) => m.textContent)).toEqual(['@bob', '@ash']);
  });

  it('starts a word after a block or line break: a mention there needs no space', () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('[quote]hello[/quote]@bob', 'bbcode', { ...opts, emotes: new Map() });
    expect([...box.querySelectorAll('.mu-mention')].map((m) => m.textContent)).toEqual(['@bob']);
    box.innerHTML = renderMessage('[list][*]hello[*]@ash[/list]', 'bbcode', { ...opts, emotes: new Map() });
    expect([...box.querySelectorAll('.mu-mention')].map((m) => m.textContent)).toEqual(['@ash']);
    box.innerHTML = renderMessage('[b]hi[/b]@bob', 'bbcode', { ...opts, emotes: new Map() });
    expect(box.querySelector('.mu-mention')).toBeNull();
  });

  it('does not make a glued @name a mention when an emote follows it', () => {
    const box = document.createElement('div');
    box.innerHTML = renderMessage('**hi**@bob:o7:', 'markdown', opts);
    expect(box.querySelector('.mu-mention')).toBeNull();
    expect(box.querySelector('img.mu-emote')).toBeTruthy();
  });

  it('detects mentions of the current user', () => { expect(mentionsMe('hey @kestrel', 'kestrel')).toBe(true); expect(mentionsMe('kestrel', 'kestrel')).toBe(false); });
});

describe('forum tags', () => {
  const forum = { ...opts, forumTags: true };
  const dom = (html: string) => Object.assign(document.createElement('div'), { innerHTML: html });

  it('renders a quote naming its author and post, with Markdown inside', () => {
    const box = dom(renderMessage('[quote="Jun, post:15"]**wired** is fine[/quote]\n\nAgreed.', 'markdown', forum));
    const quote = box.querySelector('blockquote.mu-quote');
    expect(quote?.getAttribute('data-post')).toBe('15');
    expect(quote?.querySelector('.mu-quote-head')?.textContent).toBe('Jun wrote:');
    expect(quote?.querySelector('strong')?.textContent).toBe('wired');
    expect(box.textContent).toContain('Agreed.');
  });

  it('nests quotes, and a quote without a post number has none', () => {
    const box = dom(renderMessage('[quote="A"]outer [quote="B, post:2"]inner[/quote][/quote]', 'markdown', forum));
    const outer = box.querySelector('blockquote.mu-quote');
    expect(outer?.hasAttribute('data-post')).toBe(false);
    expect(outer?.querySelector('blockquote.mu-quote')?.getAttribute('data-post')).toBe('2');
  });

  it('renders spoilers inline and details as a collapsible section', () => {
    const box = dom(renderMessage('The end: [spoiler]**he** lives[/spoiler]!\n\n[details="Logs"]line one[/details]', 'markdown', forum));
    const spoiler = box.querySelector('span.mu-spoiler');
    expect(spoiler?.getAttribute('tabindex')).toBe('0');
    expect(spoiler?.querySelector('strong')?.textContent).toBe('he');
    expect(box.querySelector('details > summary')?.textContent).toBe('Logs');
    expect(box.querySelector('details')?.textContent).toContain('line one');
  });

  it('leaves tags in code alone, and renders fenced code blocks', () => {
    const box = dom(renderMessage('`[spoiler]x[/spoiler]`\n\n```\n[quote="A"]y[/quote]\n```', 'markdown', forum));
    expect(box.querySelector('.mu-spoiler, .mu-quote')).toBeNull();
    expect(box.querySelector('pre code')?.textContent).toContain('[quote="A"]y[/quote]');
  });

  it('keeps tags as text outside forum posts, and when unclosed', () => {
    expect(dom(renderMessage('[spoiler]x[/spoiler]', 'markdown', opts)).querySelector('.mu-spoiler')).toBeNull();
    const box = dom(renderMessage('[spoiler]never closed and [quote="A"]open', 'markdown', forum));
    expect(box.querySelector('.mu-spoiler, .mu-quote')).toBeNull();
    expect(box.textContent).toContain('[spoiler]never closed');
  });

  it('never lets a quote carry markup out of the sanitiser', () => {
    const box = dom(renderMessage('[quote="<img src=x onerror=alert(1)>, post:1"]<script>alert(1)</script>[/quote][details="<b onclick=x>s</b>"]d[/details]', 'markdown', forum));
    expect(box.querySelector('script, img, [onerror], [onclick]')).toBeNull();
    expect(box.querySelector('.mu-quote-head')?.textContent).toBe('<img src=x onerror=alert(1)> wrote:');
  });
});

describe('quoteFor', () => {
  it('writes the quote the Quote button inserts', () => {
    expect(quoteFor({ body: 'Wired is fine', authorName: 'Jun', number: 15 })).toBe('[quote="Jun, post:15"]\nWired is fine\n[/quote]\n\n');
  });

  it('keeps a name from ending the attribute, and a stray closing tag from ending the quote', () => {
    const text = quoteFor({ body: 'see [/quote] here', authorName: 'J"u]n', number: 3 });
    const box = Object.assign(document.createElement('div'), { innerHTML: renderMessage(`${text}after`, 'markdown', { ...opts, forumTags: true }) });
    const quotes = box.querySelectorAll('blockquote.mu-quote');
    expect(quotes).toHaveLength(1);
    expect(quotes[0]?.textContent).toContain('see [/quote] here');
    expect(quotes[0]?.getAttribute('data-post')).toBe('3');
    expect(box.lastElementChild?.textContent).toBe('after');
  });

  const quoted = (body: string) => {
    const text = quoteFor({ body, authorName: 'Ana', number: 3 });
    return Object.assign(document.createElement('div'), { innerHTML: renderMessage(`${text}after`, 'markdown', { ...opts, forumTags: true }) });
  };

  it('keeps an opening tag the post had as text from swallowing the closing one', () => {
    for (const body of ['how do I use [quote] tags?', 'see [details="x"] here']) {
      const box = quoted(body);
      const quotes = box.querySelectorAll('blockquote.mu-quote');
      expect(quotes, body).toHaveLength(1);
      expect(quotes[0]?.querySelector('.mu-quote-head')?.textContent).toBe('Ana wrote:');
      expect(quotes[0]?.textContent).toContain(body);
      expect(box.lastElementChild?.textContent).toBe('after');
    }
  });

  it('keeps a details block whose summary says quote', () => {
    const box = quoted('[details="quotes"]x[/details]');
    expect(box.querySelectorAll('blockquote.mu-quote details')).toHaveLength(1);
  });

  it('reads tags in code the way the post renders them: as text', () => {
    const box = quoted('`[quote]` then [/quote] and more');
    const quotes = box.querySelectorAll('blockquote.mu-quote');
    expect(quotes).toHaveLength(1);
    expect(quotes[0]?.textContent).toContain('then [/quote] and more');
    expect(box.lastElementChild?.textContent).toBe('after');
  });

  it('keeps quotes already in the post, nested', () => {
    const text = quoteFor({ body: '[quote="A, post:1"]first[/quote]\nme too', authorName: 'B', number: 2 });
    const box = Object.assign(document.createElement('div'), { innerHTML: renderMessage(text, 'markdown', { ...opts, forumTags: true }) });
    expect(box.querySelectorAll('blockquote.mu-quote blockquote.mu-quote')).toHaveLength(1);
  });
});
