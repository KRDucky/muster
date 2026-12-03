import { describe, expect, it, vi } from 'vitest';
import type { DockviewApi } from 'dockview';
import { createLayoutPersister } from './persistence';
import { bindDockviewApi, getDockviewApi, unbindDockviewApi } from './actions';

function setup() {
  let screen = 'A-layout';
  const saves: [string, string][] = [];
  const timers: (() => void)[] = [];
  const p = createLayoutPersister<string>({
    snapshot: () => screen,
    save: (id, layout) => saves.push([id, layout]),
    setTimer: (fn) => { timers.push(fn); return timers.length - 1; },
    clearTimer: () => undefined,
  });
  return { p, saves, timers, show: (l: string) => { screen = l; } };
}

describe('layout persistence', () => {
  it('debounces and saves to the loaded workspace', () => {
    const { p, saves, timers } = setup();
    p.beginLoad('A'); p.endLoad();
    p.changed(); p.changed();
    timers.at(-1)?.();
    expect(saves).toEqual([['A', 'A-layout']]);
  });

  it('never writes one workspace layout into another when switching rapidly', () => {
    const { p, saves, timers, show } = setup();
    p.beginLoad('A'); p.endLoad();
    p.changed();               // A changed, save pending
    p.beginLoad('B');          // switch before the debounce fires: flush A with A's layout
    show('B-layout'); p.endLoad();
    timers.forEach((t) => t()); // stale timer from A fires after the switch
    expect(saves).toEqual([['A', 'A-layout']]);
  });

  it('ignores layout events emitted while a workspace is loading', () => {
    const { p, saves, timers } = setup();
    p.beginLoad('A');
    p.changed();
    p.endLoad();
    timers.forEach((t) => t());
    expect(saves).toEqual([]);
  });

  it('dispose drops pending work; a failing snapshot keeps the last good save', () => {
    const save = vi.fn();
    const p = createLayoutPersister({ snapshot: () => { throw new Error('disposed'); }, save, setTimer: () => 0, clearTimer: () => undefined });
    p.beginLoad('A'); p.endLoad(); p.changed(); p.flush();
    expect(save).not.toHaveBeenCalled();
    p.changed(); p.dispose(); p.flush();
    expect(save).not.toHaveBeenCalled();
  });
});

describe('Dockview API binding', () => {
  it('a late StrictMode cleanup never unbinds a newer instance', () => {
    const first = {} as DockviewApi;
    const second = {} as DockviewApi;
    bindDockviewApi(first);
    bindDockviewApi(second);   // StrictMode / Activity re-created the dock
    unbindDockviewApi(first);  // cleanup of the first instance runs afterwards
    expect(getDockviewApi()).toBe(second);
    unbindDockviewApi(second);
    expect(getDockviewApi()).toBeNull();
  });
});
