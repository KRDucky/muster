/**
 * Debounced layout persistence that is safe under rapid workspace switching.
 *
 * Every pending save is pinned to the workspace that was loaded when the change happened.
 * Before another workspace loads, the pending save is flushed to its own workspace with the
 * layout that is still on screen, so one workspace's layout can never be written into another.
 * Pure and framework-free so it is unit-tested without Dockview.
 */
export interface LayoutPersister {
  /** Call right before loading `workspaceId` into the dock. Flushes the previous workspace. */
  beginLoad(workspaceId: string): void;
  /** Call once the new layout is on screen. Changes during loading are ignored. */
  endLoad(): void;
  /** Dock reported a layout change. */
  changed(): void;
  /** Write any pending save now (e.g. before unload). */
  flush(): void;
  /** Drop pending work without saving (dock is being disposed). */
  dispose(): void;
  readonly loadedId: string | null;
}

export function createLayoutPersister<L>(opts: {
  snapshot: () => L;
  save: (workspaceId: string, layout: L) => void;
  delayMs?: number;
  setTimer?: (fn: () => void, ms: number) => unknown;
  clearTimer?: (handle: unknown) => void;
}): LayoutPersister {
  const delay = opts.delayMs ?? 400;
  const setTimer = opts.setTimer ?? ((fn, ms) => setTimeout(fn, ms));
  const clearTimer = opts.clearTimer ?? ((h) => clearTimeout(h as ReturnType<typeof setTimeout>));
  let loadedId: string | null = null;
  let loading = false;
  let pending: { id: string; handle: unknown } | null = null;

  const write = () => {
    if (!pending) return;
    const { id, handle } = pending;
    clearTimer(handle);
    pending = null;
    if (id !== loadedId || loading) return;
    let layout: L;
    try { layout = opts.snapshot(); } catch { return; } // dock already disposed: keep the last good save
    opts.save(id, layout);
  };

  return {
    get loadedId() { return loadedId; },
    beginLoad(id) { write(); loading = true; loadedId = id; },
    endLoad() { loading = false; },
    changed() {
      if (loading || loadedId === null) return;
      const id = loadedId;
      if (pending) clearTimer(pending.handle);
      pending = { id, handle: setTimer(() => { if (pending?.id === id) write(); }, delay) };
    },
    flush: write,
    dispose() { if (pending) clearTimer(pending.handle); pending = null; loadedId = null; },
  };
}
