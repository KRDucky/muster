import MarkdownIt from 'markdown-it';
import { sanitize } from '@/lib/sanitize';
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

export function renderMessage(body: string, markup: MessageMarkup, opts: { meHandle: string; emotes: ReadonlyMap<string, string> }): string {
  const html = markup === 'bbcode' ? bbobHTML(escapeHtml(body), semanticPreset()) : md.renderInline(body);
  const safe = sanitize(html, { ALLOWED_TAGS: ['b', 'strong', 'i', 'em', 'u', 's', 'code', 'a', 'span', 'br', 'blockquote', 'ul', 'ol', 'li'], ALLOWED_ATTR: ['href', 'class', 'title'] });
  return opts.emotes.size || safe.includes('@') ? decorate(safe, opts) : safe;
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
