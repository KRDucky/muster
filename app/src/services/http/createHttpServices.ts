import { createMockServices } from '@/mocks/mockServices';
import type { Services } from '../types';
import { createHttpClient, isInstanceCapabilities, negotiateApiVersion } from './client';
import { createServerAccess, type ServerAccessOptions } from './serverAccess';

/**
 * HTTP adapters replace mock methods as their server integrations land.
 * Real so far: server connections, capabilities, accounts and sessions, and direct probes.
 */
export function createHttpServices(fetcher?: typeof fetch, options: Omit<ServerAccessOptions, 'fetcher'> = {}): Services {
  const mocks = createMockServices();
  const access = createServerAccess({ ...options, fetcher });
  return {
    ...mocks,
    servers: access.servers,
    accounts: access.accounts,
    discovery: {
      ...mocks.discovery,
      async probe(input) {
        let client: ReturnType<typeof createHttpClient>;
        try {
          client = createHttpClient(input, { fetcher });
        } catch {
          return { kind: 'invalid', input };
        }
        const host = client.origin;
        try {
          const document = await client.capabilities();
          if (!isInstanceCapabilities(document) || !negotiateApiVersion(document)) {
            return { kind: 'incompatible', host, version: document.version };
          }
          return {
            kind: 'ok', host, name: document.instance.name,
            version: document.version, registration: document.registration,
          };
        } catch {
          return { kind: 'unreachable', host };
        }
      },
    },
  };
}
