import type { CommunityKind } from '@/types/models';

/** The server's starter kinds (server/src/communities/starter.rs), for mock mode. */
export const STARTER_KINDS: CommunityKind[] = [
  { id: 'milsim', name: 'Milsim unit', summary: 'Ops calendar, applications, squad voice', categories: [
    { name: 'Information', channels: [{ type: 'announcement', name: 'announcements' }, { type: 'rules', name: 'rules' }, { type: 'application', name: 'applications' }] },
    { name: 'Operations', channels: [{ type: 'calendar', name: 'operations' }, { type: 'documents', name: 'briefings' }, { type: 'text', name: 'general' }] },
    { name: 'Voice', channels: [{ type: 'net', name: 'command net' }, { type: 'voice', name: 'alpha squad' }, { type: 'voice', name: 'bravo squad' }] },
  ] },
  { id: 'clan', name: 'Gaming clan', summary: 'Chat, LFG, events, voice, clips', categories: [
    { name: 'Information', channels: [{ type: 'announcement', name: 'announcements' }, { type: 'rules', name: 'rules' }] },
    { name: 'Community', channels: [{ type: 'text', name: 'general' }, { type: 'text', name: 'looking for group' }, { type: 'calendar', name: 'events' }, { type: 'media', name: 'clips' }] },
    { name: 'Voice', channels: [{ type: 'voice', name: 'lounge' }, { type: 'voice', name: 'squad up' }] },
  ] },
  { id: 'friends', name: 'Friends', summary: 'Chat, voice, media', categories: [
    { name: 'Hangout', channels: [{ type: 'text', name: 'general' }, { type: 'media', name: 'media' }, { type: 'voice', name: 'hangout' }] },
  ] },
  { id: 'creator', name: 'Community or creator', summary: 'Welcome, forum, stream, polls', categories: [
    { name: 'Start here', channels: [{ type: 'welcome', name: 'welcome' }, { type: 'rules', name: 'rules' }, { type: 'announcement', name: 'announcements' }] },
    { name: 'Community', channels: [{ type: 'text', name: 'general' }, { type: 'forum', name: 'forum' }, { type: 'poll', name: 'polls' }] },
    { name: 'Live', channels: [{ type: 'stream', name: 'stream' }, { type: 'voice', name: 'stage' }] },
  ] },
  { id: 'blank', name: 'Blank', summary: 'Start empty', categories: [] },
];
