import { ApiError } from './client';

const MESSAGE = 'Not available on this server yet.';

/**
 * Live mode never answers from mock data (design 2026-12-11, anti-goals): a service whose
 * HTTP adapter has not landed keeps its shape, and every method rejects with `not_available`.
 */
export function notAvailable<T extends object>(service: T, message = MESSAGE): T {
  return Object.fromEntries(Object.entries(service).map(([key, value]) => [
    key,
    typeof value === 'function' ? () => Promise.reject(new ApiError('not_available', message)) : value,
  ])) as T;
}

export const isNotAvailable = (error: unknown): boolean => error instanceof ApiError && error.code === 'not_available';
