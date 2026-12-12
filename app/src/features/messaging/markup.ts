import MarkdownIt from 'markdown-it';
import DOMPurify from 'dompurify';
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
  const decorated = html
    .replace(/(^|\s)@(\w+)/g, (_m, pre: string, name: string) => `${pre}<span class="mu-mention" data-me="${name.toLowerCase() === opts.meHandle}">@${name}</span>`);
  const safe = DOMPurify.sanitize(decorated, { ALLOWED_TAGS: ['b', 'strong', 'i', 'em', 'u', 's', 'code', 'a', 'span', 'br', 'blockquote', 'ul', 'ol', 'li'], ALLOWED_ATTR: ['href', 'class', 'title', 'data-me', 'target', 'rel'] });
  return opts.emotes.size ? withEmotes(safe, opts.emotes) : safe;
}

/**
 * Replaces `:name:` in the visible text (never in links, code or attributes) with the community's
 * emote picture. Runs on sanitised HTML; the pictures are data URLs the client made itself.
 */
function withEmotes(html: string, emotes: ReadonlyMap<string, string>): string {
  const box = document.createElement('template');
  box.innerHTML = html;
  const walker = document.createTreeWalker(box.content, NodeFilter.SHOW_TEXT);
  const texts: Text[] = [];
  for (let n = walker.nextNode(); n; n = walker.nextNode()) if (!n.parentElement?.closest('a, code')) texts.push(n as Text);
  for (const text of texts) {
    const parts = text.data.split(/(:\w+:)/);
    if (parts.length === 1) continue;
    const pieces = parts.map((part) => {
      const src = /^:\w+:$/.test(part) ? emotes.get(part.slice(1, -1)) : undefined;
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
