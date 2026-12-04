/** Fetch-shaped adapter over the Rust `http_request` / `http_cancel` commands. */

export type TransportInvoke = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

interface PreparedRequest {
  url: string;
  method: string;
  headers: [string, string][];
  body: string | null;
  signal?: AbortSignal;
}

export function createRustTransport(invoke: TransportInvoke): typeof fetch {
  return async (input, init) => {
    const request = await prepare(input, init);
    if (request.signal?.aborted) throw abortError();
    const id = crypto.randomUUID();
    const payload: Record<string, unknown> = {
      id,
      method: request.method,
      url: request.url,
      headers: request.headers,
    };
    if (request.body !== null) payload.body = request.body;

    const pending = invoke('http_request', { request: payload });
    const signal = request.signal;
    if (!signal) return toResponse(await settle(pending));

    const onAbort = () => {
      void invoke('http_cancel', { id }).catch(() => undefined);
    };
    if (signal.aborted) onAbort();
    else signal.addEventListener('abort', onAbort, { once: true });
    try {
      return toResponse(await settle(pending));
    } catch (error) {
      if (signal.aborted) throw abortError();
      throw error;
    } finally {
      signal.removeEventListener('abort', onAbort);
    }
  };
}

async function prepare(input: RequestInfo | URL, init?: RequestInit): Promise<PreparedRequest> {
  const source = input instanceof Request ? input : undefined;
  const method = (init?.method ?? source?.method ?? 'GET').toUpperCase();
  const url = source?.url ?? (input instanceof URL ? input.toString() : String(input));
  const signal = init?.signal ?? source?.signal;
  let body: string | null = null;
  if (init?.body != null) body = await textBody(init.body);
  else if (source && method !== 'GET' && method !== 'HEAD') body = await source.clone().text();
  const prepared: PreparedRequest = {
    url,
    method,
    headers: headerPairs(init?.headers ?? source?.headers),
    body,
  };
  if (signal) prepared.signal = signal;
  return prepared;
}

function headerPairs(headers: HeadersInit | undefined): [string, string][] {
  if (!headers) return [];
  const pairs: [string, string][] = [];
  new Headers(headers).forEach((value, name) => {
    pairs.push([name, value]);
  });
  return pairs;
}

async function textBody(body: BodyInit): Promise<string> {
  if (typeof body === 'string') return body;
  if (body instanceof URLSearchParams) return body.toString();
  if (body instanceof Blob) return body.text();
  if (body instanceof ArrayBuffer) return new TextDecoder().decode(body);
  if (ArrayBuffer.isView(body)) return new TextDecoder().decode(body);
  throw new TypeError('Unsupported request body.');
}

async function settle<T>(pending: Promise<T>): Promise<T> {
  try {
    return await pending;
  } catch (error) {
    if (error instanceof Error) throw error;
    const message = typeof error === 'string' ? error : 'Rust transport request failed.';
    throw new TypeError(message, { cause: error });
  }
}

function toResponse(value: unknown): Response {
  if (
    !isRecord(value) ||
    typeof value.status !== 'number' ||
    typeof value.bodyBase64 !== 'string' ||
    !Array.isArray(value.headers)
  ) {
    throw new TypeError('Rust transport returned an invalid response.');
  }
  const headers = new Headers();
  for (const entry of value.headers) {
    const pair = headerNameValue(entry);
    if (!pair) continue;
    const name = pair[0];
    const headerValue = pair[1];
    if (name === undefined || headerValue === undefined) continue;
    try {
      headers.append(name, headerValue);
    } catch {
      // The page cannot set hop-by-hop headers; the body and status still stand.
    }
  }
  const empty = value.status === 204 || value.status === 205 || value.status === 304;
  return new Response(empty ? null : decodeBase64(value.bodyBase64), {
    status: value.status,
    headers,
  });
}

function headerNameValue(entry: unknown): [string, string] | undefined {
  if (!Array.isArray(entry)) return undefined;
  const name = entry.at(0);
  const headerValue = entry.at(1);
  if (typeof name !== 'string' || typeof headerValue !== 'string') return undefined;
  return [name, headerValue];
}

function decodeBase64(value: string): ArrayBuffer {
  const binary = atob(value);
  const buffer = new ArrayBuffer(binary.length);
  const bytes = new Uint8Array(buffer);
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
  return buffer;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function abortError(): DOMException {
  return new DOMException('The operation was aborted.', 'AbortError');
}
