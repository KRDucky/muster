import type { Services } from './types';
import type { MediaService } from './media';
import type { DesktopBridge } from './desktop/DesktopBridge';
/**
 * Single composition root. Swap implementations here (and only here) when the
 * Rust backend and Jitsi adapter exist:
 *   VITE_API_MODE=http  -> createHttpServices(baseUrl)   (to be written; see docs/INTEGRATION.md)
 *   VITE_MEDIA=jitsi    -> createJitsiMediaService(...)  (to be written)
 */
export interface AppContainer {
    services: Services;
    media: MediaService;
    desktop: DesktopBridge;
}
export declare function initContainer(): Promise<AppContainer>;
export declare function getContainer(): AppContainer;
export declare const services: () => Services;
export declare const media: () => MediaService;
export declare const desktop: () => DesktopBridge;
