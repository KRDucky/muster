# Prototype port

`prototype/` is the approved Claude Design prototype converted to a conventional React + Vite project. Nothing was redesigned, simplified or replaced with screenshots: every workspace preset, channel interface, admin screen, the federation browser, onboarding, preferences, palette and the docking engine run from the same code as the original.

## What was converted, and how

A Claude Design component (`design-source/Muster.dc.html`) has three parts:

| Part | Original | Port |
| --- | --- | --- |
| Template | HTML with `{{ path }}` holes, `<sc-for>`, `<sc-if>`, `style-hover` / `style-focus` attributes, inside `<x-dc>` | `src/muster/MusterTemplate.jsx`: one pure function `MusterTemplate(v)` returning JSX |
| Logic | `class Component extends DCLogic { renderVals() {…} }` in a `text/x-dc` script | `src/muster/Muster.jsx`: identical source; only `extends DCLogic` → `extends React.Component` plus `render() { return MusterTemplate(this.renderVals()) }` |
| Helmet | `<helmet>` with font `<link>`s and a `<style>` block | `index.html` (font links) + `src/muster/Muster.css` (theme tokens, resets, generated pseudo-state classes) |

`tools/convert-dc.mjs` did the template conversion mechanically. The rules:

- `{{ a.b.c }}` becomes `v.a?.b?.c` (optional chaining reproduces the runtime's "unresolved hole renders nothing"). Text holes go through `S()`, which renders `undefined/null/false` as empty.
- `<sc-for list="{{ xs }}" as="x">` becomes `(v.xs||[]).map((x,$i)=>(<React.Fragment key={$i}>…</React.Fragment>))`. Loop variables that are reserved words (`in`) are renamed (`in_`).
- `<sc-if value="{{ c }}">` becomes `{(c) ? (<>…</>) : null}`.
- `style="a:b;c:{{ d }}"` becomes a React style object; values containing holes become template literals. A whole-value `style="{{ x }}"` passes the object through.
- `style-hover="…"` / `style-focus="…"` become generated classes (`.dc-hover3:hover{… !important}`) in `Muster.css`, because inline styles cannot express pseudo-states.
- `tabindex`→`tabIndex`, `class`→`className`; static `value`/`checked` without `onChange` become `defaultValue`/`defaultChecked`; `hint-*` streaming attributes are dropped.

The DC runtime's `DCLogic` base class is a thin shim around React's class component API (`state`, `setState`, `forceUpdate`, lifecycle methods), so subclassing `React.Component` is behaviour-preserving. React is the same version (18.3.1).

Re-run the converter only if you edit a `.dc.html` source:

```bash
cd prototype
node tools/convert-dc.mjs "../design-source/Muster.dc.html" Muster src/muster
node tools/convert-dc.mjs "../design-source/Muster Design System.dc.html" DesignSystem src/design-system
```

From now on the JSX files are the source of truth; editing them by hand is expected.

## Verification done

- The converter's output was checked byte-for-byte against the committed files.
- `smoke-test.html` (React UMD + Babel standalone, no build) rendered the port with no console errors. Onboarding, Community Overview, Command & Operations and Documentation (in customize mode with dock targets and splitter grips) were checked visually.
- Not done in Claude Design (no Node available): `npm install`, `vite build`. These are standard; the only dependencies are `react`, `react-dom`, `vite`, `@vitejs/plugin-react`.

## File map (`src/muster/Muster.jsx`)

Line numbers are for the committed file.

| Lines | Contents |
| --- | --- |
| 6–13 | Storage key, helpers (`clone`, `uid`, `hue`, avatar colour, time) |
| 14–18 | Users (`U0`), presence colours, role colours, instances (`INST`) |
| 19–33 | Communities → game groups → categories → channels (`COMMS`), channel index (`CH`), channel-type icons and labels, topics |
| 34–48 | Seed messages (`SEED`), threads, unread/mention/divider seeds |
| 49–56 | Voice rooms (`ROOMS0`), live streams (`STREAMS`) |
| 57–64 | Notifications, calendar colours, events, tasks, invitations, announcements, stream-chat pool |
| 67–104 | **Module registry** (`MODS`): id, title, icon, description, category, multi-instance |
| 105 | Layout builder `L()` for presets |
| 107 | **Minimum panel widths** (`MINW`) |
| 108–119 | **Workspace presets** (`PRESETS`, `DEFAULT_WS`) |
| 121 | List-row normaliser `R()` used by every list module |
| 125–152 | Documents (Markdown), revisions, comments, forum, polls, task lists, blog, media, federation directory, instances, roles, permission catalogue, role permissions, applications, moderation log, emotes, level rewards, objectives, time zones |
| 153 | `class Muster extends React.Component` |
| 158 | `boot()`: initial state + localStorage restore (`muster.proto.v1`) |
| 196–281 | **Layout engine** (see `LAYOUT-ENGINE.md`) |
| 282–298 | Keyboard shortcuts |
| 299–326 | Voice and call actions |
| 327–370 | Chat: markup parser, drafts, send (with simulated replies), reactions, `chatView` |
| 371–438 | Module dispatch `view()` → `v_<module>()`, channel dispatch `v_channel()` → `c_<type>()`, header/breadcrumbs, overview widgets |
| 439–486 | `renderVals()`: panes, splitters, drop preview, shell (`ui`), voice bar (`bar`) |
| 487 | Onboarding (`obData`) |
| 508–544 | Popovers (switcher, workspace menu, notifications, profile, app menu, connections), palette |
| 545+ | Modals (library, save, import, confirm, share picker, preferences) |
| 600–800 | Channel types (announcements, forum, voice/rooms, stream, broadcast, welcome, rules, application, form, poll, blog, media, list), calendar, availability, event details, ops, objectives, documents, call, administration, discover |

Theme tokens, density, reduced motion and colourblind variables are at the top of `src/muster/Muster.css` (`[data-theme]`, `[data-accent]`, `[data-density]`, `[data-motion]`, `[data-cb]`).

## Reproducing the prototype outside Claude Design

1. `cd prototype && npm install && npm run dev`.
2. Local persistence uses `localStorage` key `muster.proto.v1`. Clear it to see onboarding again (or Profile → Replay first-run setup).
3. Fonts load from Google Fonts. For offline use, self-host Geist / Geist Mono (`@fontsource/geist`, `@fontsource/geist-mono`) and Material Symbols (`material-symbols` npm package) and drop the `<link>` tags.
4. `npm run build` produces `dist/` with `index.html` and `design-system.html`.

## Known quirks carried over unchanged

- The bell's "game mode" only changes the icon and suppresses the badge; there is no real notification pipeline.
- Some prompts use `window.prompt` (admin nickname, group rename).
- Week/day calendar views and availability use generated data; times are shown in a fixed CET base with offsets.
