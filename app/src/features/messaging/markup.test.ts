import { describe, expect, it } from 'vitest';
import { mentionsMe, renderMessage } from './markup';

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
