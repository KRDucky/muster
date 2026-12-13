import type { CommunityKind } from '@/types/models';
import kinds from './starterKinds.json';

/**
 * The server's starter kinds, for mock mode. starterKinds.json is what
 * `GET /api/v1/communities/kinds` serves; a server test
 * (server/src/communities/starter.rs) fails when the two differ.
 */
export const STARTER_KINDS = kinds as CommunityKind[];
