import type { MediaService } from '@/services/media';
/**
 * Simulated media adapter. Emits speaking/quality events on a timer so the UI
 * can be built without Jitsi. Replace with JitsiMediaService (see docs/INTEGRATION.md).
 */
export declare function createMockMediaService(participants: () => string[]): MediaService;
