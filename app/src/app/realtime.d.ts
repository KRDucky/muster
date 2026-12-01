import type { QueryClient } from '@tanstack/react-query';
/** Maps server push events onto the query cache. Production: WebSocket from the Rust backend. */
export declare function bindRealtime(qc: QueryClient): () => void;
