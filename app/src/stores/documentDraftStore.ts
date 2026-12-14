import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { Id } from '@/types/models';
import { bridgeStorage } from './storage';

/**
 * Unsaved document edits, persisted through the desktop bridge so switching documents,
 * closing a panel, changing workspace or restarting never loses work. A draft is cleared
 * only by a successful save or an explicit discard (or its page being deleted).
 * Each belongs to the account that wrote it (`draftKey`): signing out keeps it for that account's
 * return, and another account on this device never sees, saves or counts it. Drafts from before drafts had
 * owners (keyed by the page alone) are deleted on load: nobody can tell whose they are.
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
}

export const useDocumentDrafts = create<DocumentDraftState>()(persist((set, get) => ({
  drafts: {},
  setDraft: (key, markdown, baseRevision, base) => {
    // Not given: the base text known for this revision still holds.
    const prev = get().drafts[key];
    base ??= prev?.baseRevision === baseRevision ? prev.base : undefined;
    set({ drafts: { ...get().drafts, [key]: { markdown, baseRevision, updatedAt: new Date().toISOString(), base } } });
  },
  clearDraft: (key) => { const { [key]: _done, ...rest } = get().drafts; set({ drafts: rest }); },
  dropDoc: (docId) => set({ drafts: Object.fromEntries(Object.entries(get().drafts).filter(([key]) => !key.endsWith(`>${docId}`))) }),
}), {
  name: 'muster.documentDrafts.v1', version: 2, storage: createJSONStorage(() => bridgeStorage),
  // Version 1 could hold drafts without an owner: they go, from storage too.
  migrate: (state) => ({ drafts: Object.fromEntries(Object.entries((state as Partial<DocumentDraftState>)?.drafts ?? {}).filter(([key]) => ownerOf(key) !== undefined)) }) as DocumentDraftState,
}));

export type DocumentSource =
  | { kind: 'server'; markdown: string; revision: number }
  | { kind: 'draft'; markdown: string; revision: number }
  /** The server moved on since the draft was started. The user decides; nothing is overwritten. */
  | { kind: 'conflict'; markdown: string; revision: number; serverRevision: number };

/** Decides what the editor shows. Pure, so the guard is unit-tested. */
export function resolveDocumentSource(server: { markdown: string; revision: number }, draft: DocumentDraft | undefined): DocumentSource {
  // A draft back at the text it started from holds nothing: no conflict even if the server moved on.
  if (!draft || draft.markdown === server.markdown || draft.markdown === draft.base) return { kind: 'server', markdown: server.markdown, revision: server.revision };
  if (draft.baseRevision === server.revision) return { kind: 'draft', markdown: draft.markdown, revision: server.revision };
  return { kind: 'conflict', markdown: draft.markdown, revision: draft.baseRevision, serverRevision: server.revision };
}

/**
 * Whether closing would lose work: a draft that differs from its base and is mine (`signedInAs(owner)` is who is
 * signed in on that draft's server), or whose server account is unknown now. Another account's drafts, and any
 * without an owner, are left out.
 */
export const hasUnsavedDocuments = (signedInAs: (owner: Id) => Id | undefined) =>
  Object.entries(useDocumentDrafts.getState().drafts).some(([key, d]) => {
    if (d.markdown === d.base) return false;
    const owner = ownerOf(key);
    if (owner === undefined) return false;
    const current = signedInAs(owner);
    return current === undefined || current === owner;
  });
