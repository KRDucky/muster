import type { ApiProblem } from '@/services/types';

/**
 * Client-side rules and error text for sign-in and registration (API.md
 * "Registration", "Two-factor authentication", "Errors"; brief 3.2 and 3.27).
 * The server checks everything again; these rules only spare a round trip.
 */

/** Letters (any case, kept as typed), digits and _; the server treats names differing only in case as the same. */
export const USERNAME_RULE = /^[A-Za-z0-9_]{3,32}$/;
export const INVITE_RULE = /^[0-9a-f]{32}$/i;
export const PASSWORD_MIN = 15;
export const PASSWORD_MAX_BYTES = 1024;
export const DISPLAY_NAME_MAX = 80;
/** Login and registration limits count per minute (or hour); the UI waits this long before allowing another try. */
export const RATE_LIMIT_COOLDOWN_MS = 60_000;

export const passwordBytes = (password: string) => new TextEncoder().encode(password).length;

/**
 * Length in Unicode code points, as the server counts it (Rust `chars().count()`).
 * `String.length` counts UTF-16 code units, so an emoji would count twice.
 */
export const passwordLength = (password: string) => Array.from(password).length;

export function passwordProblem(password: string): string | null {
  const length = passwordLength(password);
  if (length < PASSWORD_MIN) return `At least ${PASSWORD_MIN} characters (${length} so far)`;
  if (passwordBytes(password) > PASSWORD_MAX_BYTES) return `At most ${PASSWORD_MAX_BYTES} bytes`;
  return null;
}

/** Spaces, dashes and case are ignored by the server; this only checks the shape before sending. */
export function normalizeSecondFactor(code: string, recovery: boolean): string | null {
  const compact = code.replace(/[\s-]/g, '').toLowerCase();
  if (recovery) return /^[a-z0-9]{20}$/.test(compact) ? compact : null;
  return /^\d{6}$/.test(compact) ? compact : null;
}

/** An accent colour from the server is untrusted: accept only `#rrggbb`, never arbitrary CSS. */
export function safeAccent(value: string | null | undefined): string | null {
  return value && /^#[0-9a-f]{6}$/i.test(value) ? value : null;
}

const MESSAGES: Record<string, string> = {
  invalid_credentials: 'Invalid username or password.',
  invalid_second_factor: 'That code is not valid or was already used. Check the time on your device, or use a recovery code.',
  account_unavailable: 'This account is unavailable. Contact the server administrator.',
  account_pending: 'Your account is waiting for administrator approval.',
  registration_closed: 'This server does not accept new accounts. The administrator creates them.',
  rate_limited: 'Too many attempts. Wait a minute, then try again. Nothing retries automatically.',
  unsupported_feature: 'This server does not offer this sign-in method.',
  validation_failed: 'Check the highlighted fields.',
};

/** One line of plain text for a problem. Unknown codes fall back to the server's own message, as text. */
export function describeProblem(problem: ApiProblem, host: string): string {
  if (problem.code === 'network') return `Could not reach ${host}. Check the address and your connection.`;
  if (problem.code === 'timeout') return `${host} did not answer in time. Try again.`;
  const known = MESSAGES[problem.code];
  if (known) return known;
  return problem.message || `${host} returned an error (${problem.code}).`;
}
