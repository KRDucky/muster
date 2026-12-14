import { createHttpServices, type HttpServiceOptions } from './http/createHttpServices';
import { tauriLink } from './http/realtimeLink';
import { createRustTransport, type TransportInvoke } from './http/rustTransport';
import type { Services } from './types';
import type { MediaService } from './media';
import type { DesktopBridge } from './desktop/DesktopBridge';
import { browserBridge } from './desktop/browserBridge';
import { createTauriBridge, isTauri } from './desktop/tauriBridge';
import { createMockServices } from '@/mocks/mockServices';
import { createMockMediaService } from '@/mocks/mockMedia';
import { useLeftOut } from '@/stores/leftOutStore';
import { useUi } from '@/stores/uiStore';

/** Single composition root for service and desktop adapters. */
export interface AppContainer { services: Services; media: MediaService; desktop: DesktopBridge }

let container: AppContainer | null = null;
/** The init in flight, so concurrent callers share it (and its listeners). */
let pending: Promise<AppContainer> | null = null;
/** The link-failure subscription: made once, kept across a failed start, retried only if it failed. */
let linkWatch: Promise<unknown> | null = null;

/** Mock services, browser HTTP, or the Rust transport. Desktop HTTP never uses webview fetch. */
export function servicesForMode(
  mode: string | undefined,
  native: boolean,
  invoke?: TransportInvoke,
  options: HttpServiceOptions = {},
): Services {
  if (mode !== 'http') return createMockServices();
  if (!native) return createHttpServices(undefined, options);
  if (!invoke) throw new Error('Desktop HTTP requires the Rust transport.');
  // The desktop bridge carries text only: files and emotes wait for it (design 2026-12-11 forums, files, emotes).
  return createHttpServices(createRustTransport(invoke), { ...options, binary: false });
}

/**
 * The web build is served by a Muster server, which is its primary connection.
 * `VITE_MUSTER_SERVER` overrides it for development, when Vite serves the page.
 */
function primaryOrigin(native: boolean): string | undefined {
  if (native) return undefined;
  return import.meta.env.VITE_MUSTER_SERVER || window.location.origin;
}

type Listen = (event: string, handler: () => void) => Promise<() => void>;

/** The desktop shell emits this when the system browser would not open a link. */
export function watchLinkFailures(listen: Listen, toast: (text: string) => void = (t) => useUi.getState().toast(t)) {
  return listen('desktop-link-open-failed', () => toast("Couldn't open the link in your browser."));
}

export function initContainer(): Promise<AppContainer> {
  if (container) return Promise.resolve(container);
  pending ??= (async (): Promise<AppContainer> => {
    const native = isTauri();
    const invoke = native ? (await import('@tauri-apps/api/core')).invoke : undefined;
    // Desktop sockets go through the Rust loop, like its HTTP.
    const listen = native ? (await import('@tauri-apps/api/event')).listen : undefined;
    const openLink = invoke && listen ? tauriLink((command, args) => invoke(command, args), listen) : undefined;
    if (listen) {
      linkWatch ??= watchLinkFailures(listen).catch((error: unknown) => {
        linkWatch = null;
        console.warn('Could not watch for failed link opens', error);
      });
    }
    const desktop = native ? await createTauriBridge() : browserBridge;
    const services = servicesForMode(
      import.meta.env.VITE_API_MODE,
      native,
      invoke ? (command, args) => invoke(command, args) : undefined,
      { storage: desktop.storage, secrets: desktop.secrets, primaryOrigin: primaryOrigin(native), autoConnect: true, openLink, onLeftOut: (list, origins) => useLeftOut.getState().set(list, origins) },
    );
    const media = createMockMediaService(() => ['rook', 'ash', 'dagny', 'mako']);
    container = { services, media, desktop };
    return container;
  })().finally(() => { pending = null; });
  return pending;
}

export function getContainer(): AppContainer {
  if (!container) throw new Error('initContainer() must run before the app renders');
  return container;
}

export const services = () => getContainer().services;
export const media = () => getContainer().media;
export const desktop = () => getContainer().desktop;
