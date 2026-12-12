import { ApiError } from '@/services/http/client';

/** A refusal in the server's words: its per-field reasons when it gave any, else its message. */
export function problemOf(e: unknown): string {
  if (e instanceof ApiError && e.fields && Object.keys(e.fields).length) return Object.values(e.fields).join(' ');
  return e instanceof Error ? e.message : String(e);
}
