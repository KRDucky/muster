import { createHttpServices } from './http/createHttpServices';
import { createRustTransport, type TransportInvoke } from './http/rustTransport';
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

/** Mock services, browser HTTP, or the Rust transport. Desktop HTTP never uses webview fetch. */
export function servicesForMode(
  mode: string | undefined,
  native: boolean,
  invoke?: TransportInvoke,
): Services {
  if (mode !== 'http') return createMockServices();
  if (!native) return createHttpServices();
  if (!invoke) throw new Error('Desktop HTTP requires the Rust transport.');
  return createHttpServices(createRustTransport(invoke));
}

export async function initContainer(): Promise<AppContainer> {
  if (container) return container;
  const native = isTauri();
  const invoke = native ? (await import('@tauri-apps/api/core')).invoke : undefined;
  const services = servicesForMode(
    import.meta.env.VITE_API_MODE,
    native,
    invoke ? (command, args) => invoke(command, args) : undefined,
  );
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
