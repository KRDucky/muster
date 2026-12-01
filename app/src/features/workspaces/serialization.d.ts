import { type WorkspaceDocument } from '@/types/workspace';
/** Versioned JSON for persistence, import/export and sharing. */
export declare class WorkspaceFormatError extends Error {
}
export declare function createWorkspaceDocument(init: Pick<WorkspaceDocument, 'id' | 'name'> & Partial<WorkspaceDocument>): WorkspaceDocument;
export declare function serializeWorkspace(doc: WorkspaceDocument): string;
/** Parses untrusted JSON (imports, shared templates). Throws WorkspaceFormatError with a user-facing message. */
export declare function parseWorkspace(text: string, newId: () => string): WorkspaceDocument;
