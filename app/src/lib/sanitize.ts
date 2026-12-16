import DOMPurify, { type Config } from 'dompurify';

const purify = DOMPurify(window);
// A link never replaces the app (that would drop voice) and never gets a handle on it.
purify.addHook('afterSanitizeAttributes', (node) => {
  // SVG links too: their tag name is lowercase, and they may carry the link as xlink:href.
  if (node.nodeName.toLowerCase() === 'a' && (node.hasAttribute('href') || node.hasAttribute('xlink:href'))) {
    node.setAttribute('target', '_blank');
    node.setAttribute('rel', 'noopener noreferrer');
  }
});

/** Every piece of server-supplied HTML the app renders goes through here. */
export const sanitize = (html: string, config: Config = {}): string => purify.sanitize(html, { ...config, RETURN_TRUSTED_TYPE: false });

/** Chat messages: inline formatting, links, quotes and lists only. */
export const CHAT_MESSAGE: Config = { ALLOWED_TAGS: ['b', 'strong', 'i', 'em', 'u', 's', 'code', 'a', 'span', 'br', 'blockquote', 'ul', 'ol', 'li'], ALLOWED_ATTR: ['href', 'class', 'title'] };
/**
 * Forum posts are whole documents: paragraphs, headings and code blocks, plus what the forum tags render to
 * (quotes with their post number, spoilers that take focus, collapsible details). No event handlers or styles.
 */
export const FORUM_POST: Config = {
  ALLOWED_TAGS: [...(CHAT_MESSAGE.ALLOWED_TAGS as string[]), 'p', 'pre', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'hr', 'div', 'details', 'summary'],
  ALLOWED_ATTR: ['href', 'class', 'title', 'tabindex', 'data-post'],
};
