import type { DockviewApi, DockviewGroupPanel } from 'dockview-react';
import type { ModuleId, ModuleParams, WorkspacePreset } from '@/types/workspace';
import { getModule } from './modules';

let counter = 0;
export const newPanelId = (module: ModuleId) => `${module}-${Date.now().toString(36)}-${(++counter).toString(36)}`;

type Position = Parameters<DockviewApi['addPanel']>[0]['position'];

/** Adds a module panel, enforcing the registry's single-instance rule and minimum sizes. */
export function addModulePanel(api: DockviewApi, module: ModuleId, params: ModuleParams = {}, position?: Position) {
  const def = getModule(module);
  if (!def.multiInstance) {
    const existing = api.panels.find((p) => p.api.component === module);
    if (existing) { existing.api.setActive(); return existing; }
  }
  const merged = { ...def.defaultParams, ...params };
  return api.addPanel({
    id: newPanelId(module),
    component: module,
    params: merged,
    title: def.getTitle?.(merged) ?? def.title,
    minimumWidth: def.minWidth,
    minimumHeight: def.minHeight,
    ...(position ? { position } : {}),
  });
}

/**
 * Builds a preset: first the top group of every column (left→right) so columns are siblings
 * in the root split, then the stacked groups below each top group, then proportional sizes.
 */
export function applyPreset(api: DockviewApi, preset: WorkspacePreset) {
  api.clear();
  const columns: DockviewGroupPanel[][] = [];

  preset.columns.forEach((col, ci) => {
    const first = col.groups[0]?.panels[0];
    if (!first) throw new Error(`Preset ${preset.id} column ${ci} is empty`);
    const prevTop = columns[ci - 1]?.[0];
    const panel = addModulePanel(api, first.module, first.params, prevTop ? { referenceGroup: prevTop, direction: 'right' } : undefined);
    columns.push([panel.group]);
  });

  preset.columns.forEach((col, ci) => {
    const stack = columns[ci]!;
    col.groups.forEach((group, gi) => {
      let anchorId: string | null = gi === 0 ? stack[0]!.activePanel?.id ?? null : null;
      group.panels.forEach((p, pi) => {
        if (gi === 0 && pi === 0) return;
        if (pi === 0) {
          const created = addModulePanel(api, p.module, p.params, { referenceGroup: stack[stack.length - 1]!, direction: 'below' });
          stack.push(created.group);
          anchorId = created.id;
        } else if (anchorId) {
          addModulePanel(api, p.module, p.params, { referencePanel: anchorId, direction: 'within' });
        }
      });
      const groupPanel = stack[gi];
      groupPanel?.panels[0]?.api.setActive();
    });
  });

  const totalW = preset.columns.reduce((a, c) => a + c.size, 0);
  preset.columns.forEach((col, ci) => {
    const stack = columns[ci]!;
    stack[0]?.api.setSize({ width: Math.round((api.width * col.size) / totalW) });
    const totalH = col.groups.reduce((a, g) => a + g.size, 0);
    col.groups.forEach((g, gi) => stack[gi]?.api.setSize({ height: Math.round((api.height * g.size) / totalH) }));
  });
}
