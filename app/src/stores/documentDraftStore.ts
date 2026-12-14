import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { Id } from '@/types/models';
import { bridgeStorage } from './storage';

/**
 * Unsaved document edits, persisted through the desktop bridge so switching documents,
 * closing a panel, changing workspace or restarting never loses work. A draft is cleared
 * only by a successful save or an explicit discard.
 */
export interface DocumentDraft {
  markdown: string; baseRevision: number; updatedAt: string;
  /** The server text the draft started from, when known: a draft equal to it holds nothing unsaved. */
  base?: string;
}

export interface DocumentDraftState {
  drafts: Record<Id, DocumentDraft>;
  setDraft(docId: Id, markdown: string, baseRevision: number, base?: string): void;
  clearDraft(docId: Id): void;
  /** Signing out of a server drops its drafts: the next account there must not see them. */
  dropServer(origin: string): void;
}

export const useDocumentDrafts = create<DocumentDraftState>()(persist((set, get) => ({
  drafts: {},
  setDraft: (docId, markdown, baseRevision, base) => set({ drafts: { ...get().drafts, [docId]: { markdown, baseRevision, updatedAt: new Date().toISOString(), base } } }),
  clearDraft: (docId) => { const rest = { ...get().drafts }; delete rest[docId]; set({ drafts: rest }); },
  dropServer: (origin) => set({ drafts: Object.fromEntries(Object.entries(get().drafts).filter(([id]) => !id.replace(/^page:/, '').startsWith(`${origin}|`))) }),
}), { name: 'muster.documentDrafts.v1', version: 1, storage: createJSONStorage(() => bridgeStorage) }));

export type DocumentSource =
  | { kind: 'server'; markdown: string; revision: number }
  | { kind: 'draft'; markdown: string; revision: number }
  /** The server moved on since the draft was started. The user decides; nothing is overwritten. */
  | { kind: 'conflict'; markdown: string; revision: number; serverRevision: number };

/** Decides what the editor shows. Pure, so the guard is unit-tested. */
export function resolveDocumentSource(server: { markdown: string; revision: number }, draft: DocumentDraft | undefined): DocumentSource {
  if (!draft || draft.markdown === server.markdown) return { kind: 'server', markdown: server.markdown, revision: server.revision };
  if (draft.baseRevision === server.revision) return { kind: 'draft', markdown: draft.markdown, revision: server.revision };
  return { kind: 'conflict', markdown: draft.markdown, revision: draft.baseRevision, serverRevision: server.revision };
}

export const hasUnsavedDocuments = () => Object.values(useDocumentDrafts.getState().drafts).some((d) => d.markdown !== d.base);
