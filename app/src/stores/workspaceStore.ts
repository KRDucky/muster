import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { Id } from '@/types/models';
import type { WorkspaceDocument } from '@/types/workspace';
import { PRESETS } from '@/features/workspaces/presets';
import { createWorkspaceDocument, parseWorkspace, serializeWorkspace } from '@/features/workspaces/serialization';
import { bridgeStorage } from './storage';

const newId = () => `ws-${crypto.randomUUID()}`;
const presetDocs = (): WorkspaceDocument[] => PRESETS.map((p) => createWorkspaceDocument({ id: p.id, name: p.name, basePresetId: p.id }));

export interface WorkspaceState {
  workspaces: WorkspaceDocument[];
  activeId: string;
  editing: boolean;
  /** Bumped to make WorkspaceHost rebuild from preset (reset). */
  resetNonce: number;
  activate(id: string): void;
  setEditing(on: boolean): void;
  saveLayout(id: string, layout: unknown): void;
  create(name: string, fromId: string, layout: unknown): string;
  duplicate(id: string): string;
  rename(id: string, name: string): void;
  remove(id: string): void;
  setLocked(id: string, locked: boolean): void;
  assign(id: string, assignment: WorkspaceDocument['assignment']): void;
  reset(id: string): void;
  importJson(text: string): string; // throws WorkspaceFormatError
  exportJson(id: string): string;
  workspaceForCommunity(communityId: Id): WorkspaceDocument | undefined;
}

export const useWorkspaces = create<WorkspaceState>()(persist((set, get) => {
  const patch = (id: string, p: Partial<WorkspaceDocument>) => set({ workspaces: get().workspaces.map((w) => (w.id === id ? { ...w, ...p, updatedAt: new Date().toISOString() } : w)) });
  const find = (id: string) => get().workspaces.find((w) => w.id === id);
  return {
    workspaces: presetDocs(),
    activeId: 'overview',
    editing: false,
    resetNonce: 0,
    activate: (id) => { if (find(id)) set({ activeId: id, editing: false }); },
    setEditing: (on) => { const w = find(get().activeId); if (!w?.locked) set({ editing: on }); },
    saveLayout: (id, layout) => patch(id, { layout }),
    create: (name, fromId, layout) => {
      const base = find(fromId);
      const doc = createWorkspaceDocument({ id: newId(), name, basePresetId: base?.basePresetId ?? null, layout });
      set({ workspaces: [...get().workspaces, doc], activeId: doc.id, editing: false });
      return doc.id;
    },
    duplicate: (id) => { const w = find(id); return w ? get().create(`${w.name} copy`, id, w.layout) : id; },
    rename: (id, name) => patch(id, { name: name.trim().slice(0, 80) || 'Untitled workspace' }),
    remove: (id) => {
      if (PRESETS.some((p) => p.id === id)) return; // built-ins can be reset, not deleted
      const rest = get().workspaces.filter((w) => w.id !== id);
      set({ workspaces: rest, activeId: get().activeId === id ? 'overview' : get().activeId });
    },
    setLocked: (id, locked) => { patch(id, { locked }); if (locked) set({ editing: false }); },
    assign: (id, assignment) => set({ workspaces: get().workspaces.map((w) => {
      const sameTarget = assignment && w.assignment?.communityId === assignment.communityId && w.assignment?.groupId === assignment.groupId;
      if (w.id === id) return { ...w, assignment };
      return sameTarget ? { ...w, assignment: null } : w; // one workspace per target
    }) }),
    reset: (id) => { patch(id, { layout: null }); set({ resetNonce: get().resetNonce + 1 }); },
    importJson: (text) => { const doc = parseWorkspace(text, newId); set({ workspaces: [...get().workspaces, doc], activeId: doc.id }); return doc.id; },
    exportJson: (id) => { const w = find(id); if (!w) throw new Error('Unknown workspace'); return serializeWorkspace({ ...w, assignment: null }); },
    workspaceForCommunity: (cid) => get().workspaces.find((w) => w.assignment?.communityId === cid),
  };
}, {
  name: 'muster.workspaces.v1',
  version: 1,
  storage: createJSONStorage(() => bridgeStorage),
  partialize: (s) => ({ workspaces: s.workspaces, activeId: s.activeId }),
}));
