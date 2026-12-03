import { createHttpServices } from './http/createHttpServices';
import type { Services } from './types';
import type { MediaService } from './media';
import type { DesktopBridge } from './desktop/DesktopBridge';
import { browserBridge } from './desktop/browserBridge';
import { createTauriBridge, isTauri } from './desktop/tauriBridge';
import { createMockServices } from '@/mocks/mockServices';
import { createMockMediaService } from '@/mocks/mockMedia';

/** Single composition root for service and desktop adapters. */
export interface AppContainer { services: Services; media: MediaService; desktop: DesktopBridge }

let container: AppContainer | null = null;

export async function initContainer(): Promise<AppContainer> {
  if (container) return container;
  const services = import.meta.env.VITE_API_MODE === 'http' ? createHttpServices() : createMockServices();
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
