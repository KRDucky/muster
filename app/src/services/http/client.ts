import type { RegistrationPolicy } from '@/types/capabilities';
import type { Page } from '../types';

const SUPPORTED_VERSIONS = ['v1'] as const;
type ApiVersion = (typeof SUPPORTED_VERSIONS)[number];

export interface Capabilities {
  software: string;
  version: string;
  apiVersions: string[];
  features: string[];
}

export interface InstanceCapabilities extends Capabilities {
  software: 'muster';
  instanceId: string;
  instance: { name: string; description: string; accentColor: string | null };
  registration: RegistrationPolicy;
  signIn: { keys: boolean; steam: boolean };
  /** Operator limits; servers before 0.3.1 publish none. */
  limits?: { maxAudioKbps: number };
  /** Where to get this server's source code (AGPL-3.0 section 13); older servers publish none. */
  sourceUrl?: string;
}

export class ApiError extends Error {
  constructor(
    public readonly code: string,
    message: string,
    public readonly status?: number,
    public readonly fields?: Record<string, string>,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

export function normalizeServerOrigin(input: string): string {
  const value = input.trim();
  const address = value.includes('://') ? value : `https://${value}`;
  try {
    const url = new URL(address);
    if (
      /^https?:\/\/[^/?#\\]+\/?$/i.test(address) &&
      !address.includes('@') &&
      !Array.from(address).some((character) => character <= ' ' || character === '\x7f') &&
      !url.username && !url.password && url.pathname === '/'
    ) return url.origin;
  } catch {
    // Present one error for invalid server addresses.
  }
  throw new ApiError('invalid_origin', 'Enter a server hostname or HTTP(S) origin.');
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isStringList(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === 'string');
}

function isCapabilities(value: unknown): value is Capabilities {
  return isRecord(value) && typeof value.software === 'string' &&
    typeof value.version === 'string' && isStringList(value.apiVersions) && isStringList(value.features);
}

export function isInstanceCapabilities(value: Capabilities): value is InstanceCapabilities {
  if (value.software !== 'muster' || !('instance' in value) || !('signIn' in value) ||
    !('registration' in value) || !('instanceId' in value)) return false;
  const { instance, signIn, registration, instanceId } = value;
  return typeof instanceId === 'string' && isRecord(instance) &&
    typeof instance.name === 'string' && typeof instance.description === 'string' &&
    (instance.accentColor === null || typeof instance.accentColor === 'string') &&
    isRecord(signIn) && typeof signIn.keys === 'boolean' && typeof signIn.steam === 'boolean' &&
    (registration === 'open' || registration === 'closed' || registration === 'invite' || registration === 'application');
}

export function negotiateApiVersion(capabilities: Capabilities): ApiVersion | undefined {
  return SUPPORTED_VERSIONS.find((version) => capabilities.apiVersions.includes(version));
}

export interface RequestOptions {
  method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE';
  body?: unknown;
  auth?: boolean;
  feature?: string;
  query?: URLSearchParams;
  signal?: AbortSignal;
  idempotencyKey?: string;
  /** A file sent as the whole request body, with its own `Content-Type` (uploads). */
  raw?: Blob;
  /** `blob`: the answer is a file, returned as a Blob (downloads). */
  as?: 'json' | 'blob';
}

interface ClientOptions {
  fetcher?: typeof fetch;
  getAccessToken?: () => string | null | Promise<string | null>;
}

/** The webview must not fetch the server origin. Desktop injects the Rust command. */
function defaultFetcher(): typeof fetch {
  if (typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window) {
    return () => Promise.reject(new TypeError('Desktop HTTP must use the Rust transport.'));
  }
  return globalThis.fetch.bind(globalThis);
}

export function createHttpClient(address: string, options: ClientOptions = {}) {
  const origin = normalizeServerOrigin(address);
  const fetcher = options.fetcher ?? defaultFetcher();
  let discovery: Promise<Capabilities> | undefined;

  async function send(url: URL, settings: RequestOptions): Promise<unknown> {
    const headers = new Headers(settings.as === 'blob' ? {} : { Accept: 'application/json' });
    if (settings.raw) headers.set('Content-Type', settings.raw.type || 'application/octet-stream');
    else if (settings.body !== undefined) headers.set('Content-Type', 'application/json');
    if (settings.idempotencyKey) headers.set('Idempotency-Key', settings.idempotencyKey);
    if (settings.auth) {
      const token = await options.getAccessToken?.();
      if (!token) throw new ApiError('unauthorized', 'Sign in to this server to continue.');
      headers.set('Authorization', `Bearer ${token}`);
    }

    const response = await fetcher(url, {
      method: settings.method ?? 'GET',
      body: settings.raw ?? (settings.body === undefined ? undefined : JSON.stringify(settings.body)),
      signal: settings.signal,
      headers,
      credentials: 'omit',
      redirect: 'error',
    });

    if (response.status === 204) return undefined;
    if (settings.as === 'blob' && response.ok) return await response.blob();
    const data: unknown = await response.json().catch(() => undefined);
    if (!response.ok) {
      if (isRecord(data) && typeof data.code === 'string' && typeof data.message === 'string') {
        const fields = isRecord(data.fields) && Object.values(data.fields).every((item) => typeof item === 'string')
          ? data.fields as Record<string, string>
          : undefined;
        throw new ApiError(data.code, data.message, response.status, fields);
      }
      throw new ApiError('http_error', `The server returned HTTP ${response.status}.`, response.status);
    }
    if (data === undefined) throw new ApiError('invalid_response', 'The server returned invalid JSON.', response.status);
    return data;
  }

  function capabilities(): Promise<Capabilities> {
    discovery ??= send(new URL('/api/capabilities', origin), { signal: AbortSignal.timeout(10_000) })
      .then((data) => {
        if (!isCapabilities(data)) throw new ApiError('invalid_response', 'Invalid capability document.');
        return data;
      })
      .catch((error: unknown) => {
        discovery = undefined;
        throw error;
      });
    return discovery;
  }

  async function request<T>(path: `/${string}`, settings: RequestOptions = {}): Promise<T> {
    const document = await capabilities();
    const version = negotiateApiVersion(document);
    if (!version) throw new ApiError('unsupported_api_version', 'This server has no supported API version.');
    if (settings.feature && !document.features.includes(settings.feature)) {
      throw new ApiError('unsupported_feature', `This server does not support ${settings.feature}.`);
    }
    const prefix = `/api/${version}/`;
    const url = new URL(`/api/${version}${path}`, origin);
    if (url.origin !== origin || !url.pathname.startsWith(prefix) || /[?#\\]/.test(path)) {
      throw new ApiError('invalid_endpoint', 'Invalid API endpoint.');
    }
    if (settings.query) url.search = settings.query.toString();
    return await send(url, settings) as T;
  }

  return {
    origin,
    capabilities,
    request,
    page<T>(path: `/${string}`, settings?: RequestOptions) {
      return request<Page<T>>(path, settings);
    },
  };
}
