import type { Services } from './types';
import type { MediaService } from './media';
import type { DesktopBridge } from './desktop/DesktopBridge';
import { browserBridge } from './desktop/browserBridge';
import { createTauriBridge, isTauri } from './desktop/tauriBridge';
import { createMockServices } from '@/mocks/mockServices';
import { createMockMediaService } from '@/mocks/mockMedia';

/**
 * Single composition root. Swap implementations here (and only here) when the
 * Rust backend and a media adapter exist:
 *   VITE_API_MODE=http     -> createHttpServices(servers)       (to be written; one connection per server, see docs/INTEGRATION.md)
 *   VITE_MEDIA=livekit     -> createLiveKitMediaService(...)    (primary candidate, to be written)
 *   VITE_MEDIA=mumble      -> createMumbleMediaService(...)     (alternative voice backend, to be written)
 */
export interface AppContainer { services: Services; media: MediaService; desktop: DesktopBridge }

let container: AppContainer | null = null;

export async function initContainer(): Promise<AppContainer> {
  if (container) return container;
  const services = createMockServices();
  const desktop = isTauri() ? await createTauriBridge() : browserBridge;
  const media = createMockMediaService(() => ['rook', 'ash', 'dagny', 'mako']);
  container = { services, media, desktop };
  return container;
}

export function getContainer(): AppContainer {
  if (!container) throw new Error('initContainer() must run before the app renders');
  return container;
}

export const services = () => getContainer().services;
export const media = () => getContainer().media;
export const desktop = () => getContainer().desktop;
