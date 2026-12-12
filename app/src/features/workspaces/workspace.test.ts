import { describe, expect, it } from 'vitest';
import { MODULES, getModule } from './modules';
import { dockviewComponents } from './registry';

describe('module registry', () => {
  it('has unique module ids with sane minimum sizes', () => {
    expect(new Set(MODULES.map((m) => m.id)).size).toBe(MODULES.length);
    MODULES.forEach((m) => { expect(m.minWidth).toBeGreaterThanOrEqual(200); expect(m.minHeight).toBeGreaterThanOrEqual(100); });
  });
  it('registers a component for every module', () => {
    expect(Object.keys(dockviewComponents).sort()).toEqual(MODULES.map((m) => m.id).sort());
  });
});
