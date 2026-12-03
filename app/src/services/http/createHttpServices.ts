import { createMockServices } from '@/mocks/mockServices';
import type { Services } from '../types';
import { createHttpClient, isInstanceCapabilities, negotiateApiVersion } from './client';

/** HTTP adapters replace mock methods as their server integrations land. */
export function createHttpServices(fetcher?: typeof fetch): Services {
  const mocks = createMockServices();
  return {
    ...mocks,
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
