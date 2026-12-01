import { WORKSPACE_FORMAT, WORKSPACE_FORMAT_VERSION, type WorkspaceDocument } from '@/types/workspace';

/** Versioned JSON for persistence, import/export and sharing. */

export class WorkspaceFormatError extends Error {}

export function createWorkspaceDocument(init: Pick<WorkspaceDocument, 'id' | 'name'> & Partial<WorkspaceDocument>): WorkspaceDocument {
  return {
    format: WORKSPACE_FORMAT,
    version: WORKSPACE_FORMAT_VERSION,
    basePresetId: null,
    assignment: null,
    locked: false,
    layout: null,
    updatedAt: new Date().toISOString(),
    ...init,
  };
}

export function serializeWorkspace(doc: WorkspaceDocument): string {
  return JSON.stringify(doc, null, 2);
}

/** Parses untrusted JSON (imports, shared templates). Throws WorkspaceFormatError with a user-facing message. */
export function parseWorkspace(text: string, newId: () => string): WorkspaceDocument {
  let raw: unknown;
  try { raw = JSON.parse(text); } catch { throw new WorkspaceFormatError('The file is not valid JSON.'); }
  if (!raw || typeof raw !== 'object') throw new WorkspaceFormatError('The file does not contain a workspace.');
  const o = migrate(raw as Record<string, unknown>);
  if (o.format !== WORKSPACE_FORMAT) throw new WorkspaceFormatError('This is not a Muster workspace file.');
  if (typeof o.name !== 'string' || !o.name.trim()) throw new WorkspaceFormatError('The workspace has no name.');
  if (o.layout !== null && (typeof o.layout !== 'object' || !('grid' in (o.layout as object)))) throw new WorkspaceFormatError('The layout section is missing or damaged.');
  return createWorkspaceDocument({
    id: newId(), // never trust imported ids
    name: o.name.slice(0, 80),
    basePresetId: typeof o.basePresetId === 'string' ? o.basePresetId : null,
    layout: o.layout ?? null,
    locked: false,
    assignment: null, // assignments are local to this user
  });
}

/** Upgrade older documents. Add a case per version bump; never mutate the input. */
function migrate(o: Record<string, unknown>): Record<string, unknown> {
  const version = typeof o.version === 'number' ? o.version : 0;
  if (version > WORKSPACE_FORMAT_VERSION) throw new WorkspaceFormatError('This workspace was made by a newer version of Muster.');
  if (version === 0) {
    // v0 = prototype export: { format: 'muster.workspace/1', name, layout: { cols, mods } }. Its layout cannot be mapped to Dockview.
    return { ...o, format: WORKSPACE_FORMAT, version: 1, layout: null, basePresetId: 'overview' };
  }
  return o;
}
