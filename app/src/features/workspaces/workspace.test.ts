import { describe, expect, it } from 'vitest';
import { createWorkspaceDocument, parseWorkspace, serializeWorkspace, WorkspaceFormatError } from './serialization';
import { PRESETS } from './presets';
import { MODULES, getModule } from './modules';
import { dockviewComponents } from './registry';

const id = () => 'new-id';

describe('workspace serialization', () => {
  it('round-trips a document and assigns a fresh id', () => {
    const doc = createWorkspaceDocument({ id: 'a', name: 'Ops night', basePresetId: 'ops', layout: { grid: {}, panels: {} } });
    const back = parseWorkspace(serializeWorkspace(doc), id);
    expect(back).toMatchObject({ id: 'new-id', name: 'Ops night', basePresetId: 'ops', locked: false, assignment: null });
  });
  it('rejects invalid JSON with a user-facing message', () => {
    expect(() => parseWorkspace('{nope', id)).toThrow(WorkspaceFormatError);
  });
  it('rejects documents from a newer version', () => {
    expect(() => parseWorkspace(JSON.stringify({ format: 'muster.workspace', version: 99, name: 'x', layout: null }), id)).toThrow(/newer version/);
  });
  it('migrates prototype (v0) exports to a preset-backed v1 document', () => {
    const v0 = JSON.stringify({ format: 'muster.workspace/1', name: 'From prototype', layout: { cols: [], mods: {} } });
    expect(parseWorkspace(v0, id)).toMatchObject({ version: 1, layout: null, basePresetId: 'overview' });
  });
});

describe('module registry and presets', () => {
  it('has unique module ids with sane minimum sizes', () => {
    expect(new Set(MODULES.map((m) => m.id)).size).toBe(MODULES.length);
    MODULES.forEach((m) => { expect(m.minWidth).toBeGreaterThanOrEqual(200); expect(m.minHeight).toBeGreaterThanOrEqual(100); });
  });
  it('registers a component for every module', () => {
    expect(Object.keys(dockviewComponents).sort()).toEqual(MODULES.map((m) => m.id).sort());
  });
  it('every preset references registered modules only', () => {
    PRESETS.forEach((p) => p.columns.forEach((c) => c.groups.forEach((g) => g.panels.forEach((panel) => expect(() => getModule(panel.module)).not.toThrow()))));
  });
  it('covers all ten required workspaces', () => {
    expect(PRESETS.map((p) => p.id)).toEqual(['overview', 'social', 'gaming', 'ops', 'streaming', 'events', 'docs', 'admin', 'discover', 'minimal']);
  });
});
