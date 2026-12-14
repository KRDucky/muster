import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { Id } from '@/types/models';
import { bridgeStorage } from './storage';

/**
 * Unsaved document edits, persisted through the desktop bridge so switching documents,
 * closing a panel, changing workspace or restarting never loses work. A draft is cleared
 * only by a successful save or an explicit discard (or its page being deleted).
 * Each belongs to the account that wrote it (`draftKey`): signing out keeps it for that account's
 * return, and another account on this device never sees, saves or counts it.
 */
export interface DocumentDraft {
  markdown: string; baseRevision: number; updatedAt: string;
  /** The server text the draft started from, when known: a draft equal to it holds nothing unsaved. */
  base?: string;
}

/** A draft's key: the author (my user id on the document's server) and the document or page. */
export const draftKey = (owner: Id, docId: Id) => `${owner}>${docId}`;
const ownerOf = (key: string) => (key.includes('>') ? key.slice(0, key.indexOf('>')) : undefined);

export interface DocumentDraftState {
  /** By `draftKey`. */
  drafts: Record<string, DocumentDraft>;
  setDraft(key: string, markdown: string, baseRevision: number, base?: string): void;
  clearDraft(key: string): void;
  /** A deleted page's drafts, every account's: they can never be saved now. */
  dropDoc(docId: Id): void;
  /** A draft from before drafts had owners (keyed by the page alone) goes to the first account that opens the page. */
  adopt(owner: Id, docId: Id): void;
}

export const useDocumentDrafts = create<DocumentDraftState>()(persist((set, get) => ({
  drafts: {},
  setDraft: (key, markdown, baseRevision, base) => set({ drafts: { ...get().drafts, [key]: { markdown, baseRevision, updatedAt: new Date().toISOString(), base } } }),
  clearDraft: (key) => { const rest = { ...get().drafts }; delete rest[key]; set({ drafts: rest }); },
  dropDoc: (docId) => set({ drafts: Object.fromEntries(Object.entries(get().drafts).filter(([key]) => key !== docId && !key.endsWith(`>${docId}`))) }),
  adopt: (owner, docId) => {
    const { [docId]: old, ...rest } = get().drafts;
    if (old && !rest[draftKey(owner, docId)]) set({ drafts: { ...rest, [draftKey(owner, docId)]: old } });
  },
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

/** Unsaved work of the accounts signed in now (`isMine(owner)`); a draft equal to its base holds none. */
export const hasUnsavedDocuments = (isMine: (owner: Id) => boolean) =>
  Object.entries(useDocumentDrafts.getState().drafts).some(([key, d]) => { const owner = ownerOf(key); return d.markdown !== d.base && (owner === undefined ? false : isMine(owner)); });
