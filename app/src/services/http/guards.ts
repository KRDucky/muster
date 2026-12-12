/** Checks for JSON from a server: what the adapters accept before mapping a reply to models. */
export type Rec = Record<string, unknown>;
/** A JSON object (not an array, not null). */
export const isRec = (v: unknown): v is Rec => typeof v === 'object' && v !== null && !Array.isArray(v);
export const str = (v: unknown): v is string => typeof v === 'string';
export const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
export const strOrNull = (v: unknown): v is string | null => v === null || str(v);
export const numOrNull = (v: unknown): v is number | null => v === null || num(v);
