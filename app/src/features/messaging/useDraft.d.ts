/** Per-channel message drafts, persisted through the desktop bridge so they survive restarts. */
export declare function useDraft(channelId: string): [string, (v: string) => void];
