import MarkdownIt from 'markdown-it';
import DOMPurify from 'dompurify';
import bbobHTML from '@bbob/html';
import presetHTML5 from '@bbob/preset-html5';
import type { MessageMarkup } from '@/types/models';

/**
 * Message rendering: Markdown via markdown-it, BBCode via @bbob, both sanitised by DOMPurify.
 * Custom emotes (:name:) and mentions (@name) are post-processed into spans.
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

export function renderMessage(body: string, markup: MessageMarkup, opts: { meHandle: string; emotes: ReadonlySet<string> }): string {
  const html = markup === 'bbcode' ? bbobHTML(escapeHtml(body), semanticPreset()) : md.renderInline(body);
  const decorated = html
    .replace(/(^|\s)@(\w+)/g, (_m, pre: string, name: string) => `${pre}<span class="mu-mention" data-me="${name.toLowerCase() === opts.meHandle}">@${name}</span>`)
    .replace(/:(\w+):/g, (m, name: string) => (opts.emotes.has(name) ? `<span class="mu-emote" title=":${name}:">${name}</span>` : m));
  return DOMPurify.sanitize(decorated, { ALLOWED_TAGS: ['b', 'strong', 'i', 'em', 'u', 's', 'code', 'a', 'span', 'br', 'blockquote', 'ul', 'ol', 'li'], ALLOWED_ATTR: ['href', 'class', 'title', 'data-me', 'target', 'rel'] });
}

export const mentionsMe = (body: string, meHandle: string) => new RegExp(`(^|\\s)@${meHandle}\\b`, 'i').test(body);

function escapeHtml(s: string) {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c] ?? c);
}
