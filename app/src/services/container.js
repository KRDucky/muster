import { browserBridge } from './desktop/browserBridge';
import { createTauriBridge, isTauri } from './desktop/tauriBridge';
import { createMockServices } from '@/mocks/mockServices';
import { createMockMediaService } from '@/mocks/mockMedia';
let container = null;
export async function initContainer() {
    if (container)
        return container;
    const services = createMockServices();
    const desktop = isTauri() ? await createTauriBridge() : browserBridge;
    const media = createMockMediaService(() => ['rook', 'ash', 'dagny', 'mako']);
    container = { services, media, desktop };
    return container;
}
export function getContainer() {
    if (!container)
        throw new Error('initContainer() must run before the app renders');
    return container;
}
export const services = () => getContainer().services;
export const media = () => getContainer().media;
export const desktop = () => getContainer().desktop;
