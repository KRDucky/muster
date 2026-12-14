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
