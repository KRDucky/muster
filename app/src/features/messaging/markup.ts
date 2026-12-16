import MarkdownIt from 'markdown-it';
import { CHAT_MESSAGE, FORUM_POST, sanitize } from '@/lib/sanitize';
import bbobHTML from '@bbob/html';
import presetHTML5 from '@bbob/preset-html5';
import type { MessageMarkup } from '@/types/models';

/**
 * Message rendering: Markdown via markdown-it, BBCode via @bbob, both sanitised by DOMPurify.
 * Mentions (@name) become spans; custom emotes (:name:) become their pictures, in text only.
 * Raw HTML in messages is never allowed.
 */
const md = new MarkdownIt({ html: false, linkify: true, breaks: true });

// Semantic BBCode formatting without unsafe inline CSS.
const semanticPreset = presetHTML5.extend((tags) => ({
  ...tags,
  b: (node) => ({ tag: 'strong', content: node.content }),
  i: (node) => ({ tag: 'em', content: node.content }),
  u: (node) => ({ tag: 'u', content: node.content }),
  s: (node) => ({ tag: 's', content: node.content }),
  code: (node) => ({ tag: 'code', content: node.content }),
}));

export function renderMessage(body: string, markup: MessageMarkup, opts: { meHandle: string; emotes: ReadonlyMap<string, string>; forumTags?: boolean }): string {
  const forum = !!opts.forumTags && markup === 'markdown';
  const html = markup === 'bbcode' ? bbobHTML(escapeHtml(body), semanticPreset()) : forum ? renderForum(parseForumTags(body)) : md.renderInline(body);
  const safe = sanitize(html, forum ? FORUM_POST : CHAT_MESSAGE);
  return opts.emotes.size || safe.includes('@') ? decorate(safe, opts) : safe;
}

// ---- Forum tags (Discourse style: Markdown plus three BBCode-like tags) ----

/** Forum posts: block Markdown with `[spoiler]…[/spoiler]` as an inline rule (so code spans keep it as text). */
const forumMd = new MarkdownIt({ html: false, linkify: true, breaks: true });
forumMd.inline.ruler.before('link', 'spoiler', (state, silent) => {
  const open = '[spoiler]';
  const close = '[/spoiler]';
  const start = state.pos;
  if (!state.src.startsWith(open, start)) return false;
  const end = state.src.indexOf(close, start + open.length);
  if (end < 0 || end > state.posMax) return false;
  if (!silent) {
    const max = state.posMax;
    const opening = state.push('spoiler_open', 'span', 1);
    opening.attrSet('class', 'mu-spoiler');
    opening.attrSet('tabindex', '0');
    state.pos = start + open.length;
    state.posMax = end;
    state.md.inline.tokenize(state);
    state.push('spoiler_close', 'span', -1);
    state.posMax = max;
  }
  state.pos = end + close.length;
  return true;
});

type ForumNode = string | { kind: 'quote'; name: string; post: number | null; children: ForumNode[] } | { kind: 'details'; summary: string; children: ForumNode[] };
type Open = { kind: 'quote' | 'details'; raw: string; attr: string; children: ForumNode[] };

const TAG = /\[quote(?:="([^"\]\n]*)")?\]|\[\/quote\]|\[details="([^"\]\n]*)"\]|\[\/details\]/g;

/** Where code is (fenced blocks and inline spans): tags there are text. */
function codeRanges(body: string): [number, number][] {
  const ranges: [number, number][] = [];
  for (const m of body.matchAll(/^ {0,3}(`{3,}|~{3,})[^\n]*\n[\s\S]*?(?:^ {0,3}\1[^\n]*$|(?![\s\S]))/gm)) ranges.push([m.index, m.index + m[0].length]);
  for (const m of body.matchAll(/(`+)(?!`)[\s\S]*?(?<!`)\1(?!`)/g)) {
    if (!ranges.some(([a, b]) => m.index >= a && m.index < b)) ranges.push([m.index, m.index + m[0].length]);
  }
  return ranges;
}

/** The quote and details tags of a post as a tree; an unmatched tag stays as text. */
function parseForumTags(body: string): ForumNode[] {
  const code = codeRanges(body);
  const root: ForumNode[] = [];
  const stack: Open[] = [];
  const here = () => stack.at(-1)?.children ?? root;
  let last = 0;
  for (const m of body.matchAll(TAG)) {
    if (code.some(([a, b]) => m.index >= a && m.index < b)) continue;
    const tag = m[0];
    const closes = tag.startsWith('[/');
    const kind = tag.startsWith('[quote') || tag === '[/quote]' ? 'quote' : 'details';
    if (closes && stack.at(-1)?.kind !== kind) continue; // stray closing tag: text
    here().push(body.slice(last, m.index));
    last = m.index + tag.length;
    if (!closes) { stack.push({ kind, raw: tag, attr: m[1] ?? m[2] ?? '', children: [] }); continue; }
    const done = stack.pop()!;
    if (done.kind === 'quote') {
      const [, name = '', post] = /^(.*?)(?:,\s*post:(\d+))?\s*$/.exec(done.attr) ?? [];
      here().push({ kind: 'quote', name: name.trim(), post: post ? Number(post) : null, children: done.children });
    } else here().push({ kind: 'details', summary: done.attr, children: done.children });
  }
  here().push(body.slice(last));
  // Tags never closed are text again, with what followed them.
  while (stack.length) {
    const open = stack.pop()!;
    here().push(open.raw, ...open.children);
  }
  return root;
}

/** Joins neighbouring text (an unclosed tag's text rejoins its paragraph), then renders. */
function renderForum(nodes: ForumNode[]): string {
  const merged: ForumNode[] = [];
  for (const n of nodes) {
    const prev = merged.at(-1);
    if (typeof n === 'string' && typeof prev === 'string') merged[merged.length - 1] = prev + n;
    else merged.push(n);
  }
  return merged.map((n) => {
    if (typeof n === 'string') return n.trim() ? forumMd.render(n) : '';
    const inner = renderForum(n.children);
    if (n.kind === 'details') return `<details><summary>${escapeHtml(n.summary)}</summary>${inner}</details>`;
    const head = n.name ? `<div class="mu-quote-head">${escapeHtml(n.name)} wrote:</div>` : '';
    return `<blockquote class="mu-quote"${n.post ? ` data-post="${n.post}"` : ''}>${head}${inner}</blockquote>`;
  }).join('');
}

/**
 * What the Quote button inserts: the post inside `[quote="NAME, post:N"]`. Quotes already in the post stay and nest;
 * a closing tag the post had as text is escaped, so it can't end this quote early; the name can't end the attribute.
 */
export function quoteFor(post: { body: string; authorName: string; number: number }): string {
  const name = post.authorName.replace(/"/g, "'").replace(/[\]\n]/g, ' ');
  // Pair the tags exactly as parseForumTags will (code skipped, quote and details on one stack); any tag left
  // unpaired is escaped (`\]` renders as `]` but no longer reads as a tag), so it can't open or close this quote.
  const code = codeRanges(post.body);
  const paired = new Set<number>();
  const stack: { kind: string; at: number }[] = [];
  for (const m of post.body.matchAll(TAG)) {
    if (code.some(([a, b]) => m.index >= a && m.index < b)) continue;
    const kind = m[0].startsWith('[quote') || m[0] === '[/quote]' ? 'quote' : 'details';
    if (!m[0].startsWith('[/')) { stack.push({ kind, at: m.index }); continue; }
    if (stack.at(-1)?.kind !== kind) continue;
    paired.add(stack.pop()!.at).add(m.index);
  }
  let body = '';
  let last = 0;
  for (const m of post.body.matchAll(TAG)) {
    if (paired.has(m.index) || code.some(([a, b]) => m.index >= a && m.index < b)) continue;
    body += `${post.body.slice(last, m.index)}${m[0].slice(0, -1)}\\]`;
    last = m.index + m[0].length;
  }
  body += post.body.slice(last);
  return `[quote="${name}, post:${post.number}"]\n${body}\n[/quote]\n\n`;
}

/**
 * Turns `@name` into a mention and `:name:` into the community's emote picture, in the visible text only
 * (never in links, code or attributes). Runs on sanitised HTML; the pictures are data URLs the client made itself.
 */
function decorate(html: string, { meHandle, emotes }: { meHandle: string; emotes: ReadonlyMap<string, string> }): string {
  const box = document.createElement('template');
  box.innerHTML = html;
  const walker = document.createTreeWalker(box.content, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  // Each text with the character before it in the message: `**hi**@bob` is not a mention.
  // A line break or a block (quote, list item) starts a new word, like a space.
  const texts: { text: Text; glued: boolean }[] = [];
  let before = '';
  let block: Element | null = null;
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (n instanceof Element) { if (n.nodeName === 'BR') before = ' '; continue; }
    const inBlock = n.parentElement?.closest('blockquote, li') ?? null;
    if (inBlock !== block) { before = ' '; block = inBlock; }
    const data = (n as Text).data;
    if (!n.parentElement?.closest('a, code')) texts.push({ text: n as Text, glued: before !== '' && !/\s/.test(before) });
    before = data.at(-1) ?? before;
  }
  for (const { text, glued } of texts) {
    // A leading `_` (a word character) stands for glued text before the node, so `@` there is no mention.
    const parts = `${glued ? '_' : ' '}${text.data}`.split(/(:\w+:|(?<=^|\s)@\w+)/);
    parts[0] = parts[0]!.slice(1);
    if (parts.length === 1) continue;
    // Odd parts are the matches; even parts are plain text between them, whatever they look like.
    const pieces = parts.map((part, i) => {
      if (i % 2 === 0) return document.createTextNode(part);
      if (part.startsWith('@')) {
        const mention = Object.assign(document.createElement('span'), { className: 'mu-mention', textContent: part });
        mention.dataset.me = String(part.slice(1).toLowerCase() === meHandle.toLowerCase());
        return mention;
      }
      const src = emotes.get(part.slice(1, -1));
      if (!src || !src.startsWith('data:image/')) return document.createTextNode(part);
      return Object.assign(document.createElement('img'), { className: 'mu-emote', src, alt: part, title: part });
    });
    text.replaceWith(...pieces);
  }
  return box.innerHTML;
}

export const mentionsMe = (body: string, meHandle: string) => new RegExp(`(^|\\s)@${meHandle}\\b`, 'i').test(body);

function escapeHtml(s: string) {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c] ?? c);
}
