// Application domain models. These mirror the planned REST/WebSocket payloads
// from the Rust backend. Keep them serialisable (no functions, no Dates: ISO strings).
export const CHANNEL_TYPES = [
    'text', 'announcement', 'forum', 'voice', 'stream', 'welcome', 'rules', 'calendar',
    'scheduling', 'application', 'form', 'poll', 'blog', 'media', 'list', 'documents',
    'dm', 'group-dm',
];
