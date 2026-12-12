import type { LucideIcon } from 'lucide-react';
import type { Id } from './models';

/** Every dockable panel type is registered once under a stable id. */
export type ModuleId =
  | 'navigator' | 'channel' | 'direct-messages' | 'voice-room' | 'call' | 'members' | 'friends'
  | 'communities' | 'activity' | 'unread' | 'upcoming-events' | 'active-voice' | 'live-now'
  | 'invitations' | 'announcements' | 'my-tasks' | 'notifications'
  | 'stream-player' | 'stream-chat' | 'stream-browser' | 'viewers' | 'broadcast'
  | 'calendar' | 'availability' | 'event-details' | 'operation' | 'objectives'
  | 'forum-board'
  | 'document-tree' | 'document-editor' | 'document-outline' | 'document-revisions' | 'document-comments' | 'document-related'
  | 'administration' | 'discover' | 'connections' | 'capabilities' | 'steam-friends' | 'transmit-targets';

export type ModuleCategory = 'Overview' | 'Navigation' | 'Communication' | 'Voice & video' | 'People' | 'Streaming' | 'Planning' | 'Operations' | 'Documents' | 'Management';

/** Per-instance configuration stored in the layout (Dockview panel params). */
export interface ModuleParams {
  channelId?: Id;
  roomId?: Id;
  streamId?: Id;
  documentId?: Id;
  calendarView?: 'month' | 'week' | 'day' | 'agenda';
  communityScope?: Id | 'all';
  threadId?: Id;
  serverId?: Id;
}

/**
 * Panel metadata only. Components are attached in features/workspaces/registry.tsx so that
 * layout code, presets, the palette and the library never import panel components (no cycles).
 */
export interface ModuleDefinition {
  id: ModuleId;
  title: string;
  description: string;
  icon: LucideIcon;
  category: ModuleCategory;
  /** Allow several panels of this module in one workspace (e.g. two chat channels). */
  multiInstance: boolean;
  minWidth: number;
  minHeight: number;
  defaultParams?: ModuleParams;
  /** Title shown on the tab; may depend on params (e.g. channel name). */
  getTitle?: (params: ModuleParams) => string;
}

/** Declarative layout used for presets. Converted to Dockview calls at load time. */
export interface PresetPanel { module: ModuleId; params?: ModuleParams }
export interface PresetGroup { size: number; panels: PresetPanel[] }
export interface PresetColumn { size: number; groups: PresetGroup[] }
export interface WorkspacePreset { id: string; name: string; icon: LucideIcon; description: string; columns: PresetColumn[] }

export const WORKSPACE_FORMAT = 'muster.workspace' as const;
export const WORKSPACE_FORMAT_VERSION = 1 as const;

/** Versioned, portable workspace document used for persistence, import/export and sharing. */
export interface WorkspaceDocument {
  format: typeof WORKSPACE_FORMAT;
  version: typeof WORKSPACE_FORMAT_VERSION;
  id: string;
  name: string;
  basePresetId: string | null;
  /** Opens automatically for this community or game group. */
  assignment: { communityId?: Id; groupId?: Id } | null;
  locked: boolean;
  /** Output of DockviewApi.toJSON(); null means "use the preset". */
  layout: unknown | null;
  updatedAt: string;
}
