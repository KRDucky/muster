# The prototype's layout engine

The approved prototype does not use a docking library. It has a small custom engine (~90 lines, `prototype/src/muster/Muster.jsx` lines 196–281 plus `renderVals()`), built so the design could be explored without dependencies. The production app replaces it with Dockview; this document describes the engine so the behaviour can be matched.

## Data model

One layout per workspace, stored in `state.layouts[workspaceId]`:

```ts
type Layout = {
  cols: Column[];              // left → right
  mods: Record<ModId, Module>; // module instances (type + params like ch, room, view, sel)
  floats: Float[];             // detached panels
};
type Column = { id: string; w: number; groups: Group[] };           // w = relative weight
type Group  = { id: string; h: number; tabs: ModId[]; active: number; collapsed: boolean }; // h = relative weight
type Float  = { id: ModId; x: number; y: number; w: number; h: number; mon: string };       // px, workspace-relative
```

So the model is **columns of stacked tab groups**, two levels deep. Every group is a "pane" with a tab strip. There is no arbitrary nesting (a column cannot contain a horizontal split), which keeps geometry and drop logic simple.

Presets are written with `L([[w, [[h, [modules…]], …]], …])` (line 105) and are built lazily the first time a workspace is opened (`lay()` / `build()`).

All mutations go through `mut(fn)`: it clones the current layout, applies `fn`, and writes it back with a functional `setState`, so several mutations in one tick compose correctly.

## Geometry (`rects`)

Given the measured workspace size `W×H` (ResizeObserver plus a resize listener, re-measured after scale changes) and gap `g` (4px, 6px while editing):

1. Minimum width per column = max of `MINW[type]` of the active module in each of its groups (default 220).
2. Column widths are proportional to `w`, but columns below their minimum are pinned to it and the rest share the remaining width (three-pass relaxation). If the minimums exceed the space, the space is shared by minimum.
3. Within a column, collapsed groups get 31px (tab strip only); the others share the remaining height by `h`, with a 60px floor.
4. Output: one rect per group plus splitter rects (4px gap + 2px on each side).

Panes are rendered as absolutely positioned `<section>`s. A maximised group gets the full workspace rect and the others are not rendered. Floats render on top with their own px rects.

## Interactions

| Interaction | Implementation |
| --- | --- |
| Activate tab | `activate(gid, i)`; also expands a collapsed group. Arrow keys cycle tabs. |
| Resize | `spDown` captures pixel sizes and weights of the two neighbours; `onMove` converts the pointer delta into new weights, clamped to the column minimums (`_mins`) or 70px for group heights. Disabled when locked. |
| Drag a tab (edit mode only) | `tabDown` records the start; after 5px `onMove` hit-tests (`hit()`): within 20px of the workspace's left or right edge → new outer column; inside a pane, the nearest edge within 25% → split left/right/top/bottom; the header or centre → add as a tab. A preview rect, a five-target compass and a ghost label are rendered. `applyDrop` removes the tab from its source (deleting empty groups and columns) and inserts it. Left/right on a multi-group column inserts a whole new column (model limitation). |
| Keyboard move | Alt+Shift+Arrows on a focused tab while editing: left/right moves into the neighbouring column (or a new edge column), up/down into the neighbouring group or splits. |
| Collapse / maximise | Flags on the group / `state.max`. Esc restores. |
| Detach | Moves the module into `floats` (simulated window with a "monitor" label and Dock/Move/Close). Floats can be dragged and resized. |
| Close | Removes the tab or the whole group. Sessions (voice, call, stream, PiP) are separate state and are never touched. |
| Open module / channel | `openModule` focuses an existing single-instance module or inserts a new tab into the focused (else largest) group. `openChannel` reuses a tab already showing that channel, else retargets the active channel tab, else opens a new one (with a 300ms loading skeleton). |
| Lock | Disables edit mode and splitters. |
| Persistence | The whole layouts map is saved to `localStorage` (debounced 500ms). Save as / duplicate snapshot a layout into a custom workspace; reset rebuilds from the preset or snapshot; export/import use `{ format: 'muster.workspace/1', name, layout }`. |

## Mapping to Dockview (production)

| Prototype | Dockview (`app/src/features/workspaces/`) |
| --- | --- |
| Column / Group / tabs | Gridview branches / `DockviewGroupPanel` / panels |
| `MODS` registry | `registry.tsx` (`MODULES`) with `minWidth/minHeight` passed as `minimumWidth/minimumHeight` |
| `PRESETS` + `L()` | `presets.ts` (same columns → groups → panels shape) + `applyPreset()` |
| `hit()` / compass / preview | Built-in drop targets and overlays |
| Splitters | Built-in sashes (styled via `--dv-*` tokens) |
| Floats | `addFloatingGroup`; real windows via `addPopoutGroup` or the Tauri bridge |
| `max` | `group.api.maximize()` |
| Lock | `disableDnd` + `group.locked` |
| `layouts` in localStorage | `toJSON()` per workspace document (versioned, `muster.workspace` v1) |

Dockview supports arbitrary nesting, so the prototype's left/right-on-a-multi-group-column limitation disappears. `app/src/features/workspaces/serialization.ts` migrates prototype exports (v0) by falling back to the preset, because the two layout formats are not convertible one-to-one.
