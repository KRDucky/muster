import DOMPurify, { type Config } from 'dompurify';

const purify = DOMPurify(window);
// A link never replaces the app (that would drop voice) and never gets a handle on it.
purify.addHook('afterSanitizeAttributes', (node) => {
  if (node.tagName === 'A' && node.hasAttribute('href')) {
    node.setAttribute('target', '_blank');
    node.setAttribute('rel', 'noopener noreferrer');
  }
});

/** Every piece of server-supplied HTML the app renders goes through here. */
export const sanitize = (html: string, config: Config = {}): string => purify.sanitize(html, { ...config, RETURN_TRUSTED_TYPE: false });
