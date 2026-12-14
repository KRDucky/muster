import { createMockServices } from '@/mocks/mockServices';
import type { Services } from '../types';
import { ApiError, createHttpClient, isInstanceCapabilities, negotiateApiVersion } from './client';
import { createServerAccess, type ServerAccessOptions } from './serverAccess';
import { createRealtime } from './realtime';
import { createIndexerAccess } from './indexers';
import { browserLink, type OpenLink } from './realtimeLink';
import { notAvailable } from './notAvailable';
import { createIdentity } from './identity';
import { createCommunities, liveCommunities } from './communities';
import { createMessaging } from './messages';
import { createAdministration, liveAdministration } from './administration';
import { createNotifications } from './notifications';
import { createFiles } from './files';
import { createForums, liveCollaboration } from './forums';
import { createCollaboration } from './collaboration';
import { createCalendar } from './calendar';
import { createDocuments, createPages } from './documents';

/** Features that need bytes over HTTP, which the desktop's text-only bridge can't carry yet. */
const TEXT_ONLY_REFUSES = new Set(['files', 'emotes']);

export interface HttpServiceOptions extends Omit<ServerAccessOptions, 'fetcher'> {
  /** How realtime sockets are opened: the browser's WebSocket unless the desktop passes its Rust link. */
  openLink?: OpenLink;
  /** Servers left out of a list merged across servers (`list` names it, e.g. `communities`). */
  onLeftOut?: (list: string, origins: string[]) => void;
  /** `false` when HTTP cannot carry bytes (the desktop's text-only bridge): files and emotes are refused. */
  binary?: boolean;
}

/**
 * HTTP adapters replace mock methods as their server integrations land.
 * Real so far: server connections, capabilities, accounts and sessions, direct probes, indexers
 * (directory search), the realtime socket, communities (with their channels, categories and groups),
 * direct messages, notifications, messages, files and emotes (web only), forums, polls, task lists, forms, calendars and availability, documents, blogs and channel pages, and of administration the Discord import, channel archive, applications and roles (list, create, edit, reorder, clone, delete). Everything else rejects with `not_available`.
 */
export function createHttpServices(fetcher?: typeof fetch, options: HttpServiceOptions = {}): Services {
  const { openLink = browserLink(), onLeftOut = () => {}, binary = true, ...accessOptions } = options;
  // Every service starts as "not available"; live adapters below replace what has landed.
  const mocks = createMockServices();
  const pending = Object.fromEntries(Object.entries(mocks).map(([name, service]) => [name, notAvailable(service)])) as Services;
  const access = createServerAccess({ ...accessOptions, fetcher });
  const realtime = createRealtime(access.servers, access.session, openLink);
  const identity = createIdentity(access.api, realtime, access.servers);
  const communities = liveCommunities(mocks.communities, createCommunities(access.api, identity.directory, access.servers, onLeftOut));
  // Without binary transport, files and emotes are refused: don't offer them, so attach and the emote picker stay hidden.
  const servers: Services['servers'] = binary ? access.servers : {
    ...access.servers,
    async capabilities(origin) {
      const caps = await access.servers.capabilities(origin);
      return { ...caps, features: caps.features?.filter((f) => !TEXT_ONLY_REFUSES.has(f)) };
    },
  };
  return {
    ...pending,
    identity,
    communities,
    notifications: createNotifications(access.api, onLeftOut),
    administration: liveAdministration(mocks.administration, createAdministration(access.api, communities)),
    messaging: createMessaging(access.api),
    files: createFiles(access.api, { binary }),
    collaboration: liveCollaboration(mocks.collaboration, createForums(access.api), createCollaboration(access.api, onLeftOut)),
    documents: createDocuments(access.api),
    pages: createPages(access.api),
    calendar: binary ? createCalendar(access.api, onLeftOut) : {
      ...createCalendar(access.api, onLeftOut),
      // The desktop transport carries text only for now; the export arrives as a file.
      exportIcs: () => Promise.reject(new ApiError('not_available', 'Calendar export works in the web client for now.')),
    },
    servers,
    accounts: access.accounts,
    realtime,
    discovery: {
      ...createIndexerAccess({ fetcher, storage: accessOptions.storage }),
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
