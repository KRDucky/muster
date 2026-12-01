# Engineering handoff

Read this first if you are picking up Muster in Claude Code or any other development environment.

## The two codebases

- **`prototype/`** is the reference. It is the approved design, converted from Claude Design to a normal React + Vite project with no proprietary runtime. It is one large class component plus a generated template: good for answering "what should this do and look like?", not designed for long-term maintenance.
- **`app/`** is the foundation to build on: the same product split into typed feature modules, Dockview for docking, service contracts for the Rust backend, a media contract for Jitsi, and a desktop bridge for Tauri. It covers every workspace preset and channel type, but some interactions are lighter than the prototype (listed in `FEATURES.md`). It has not been compiled yet.

Use `prototype/` side by side with `app/` and bring `app/` up to parity screen by screen.

## Order of work

1. **Run the reference.** `cd prototype && npm install && npm run dev`. Walk all ten workspaces (Alt+1…Alt+0), Customize mode, the palette (Ctrl+K), Preferences and onboarding.
2. **Make `app/` compile.** `cd app && npm install && npm run typecheck && npm run lint && npm test`. Expect small API mismatches with the installed Dockview 4 and Tiptap 2 versions; `app/docs/FEATURES.md › Known limitations` lists the APIs to check. Commit the generated `package-lock.json`.
3. **Visual parity pass.** Compare each preset in both apps at 1280×720, 1920×1080 and 2560×1440. Tokens are already identical (`app/src/styles/tokens.css` ⇔ `prototype/src/muster/Muster.css`). Port the details listed under "Parity gaps".
4. **Onboarding.** Port `obData()` (prototype `Muster.jsx`, line ~487) into `app/src/features/onboarding/` as a Radix dialog flow.
5. **Backend.** Implement `Services` over HTTP + WebSocket (`app/docs/INTEGRATION.md`). Swap it in `app/src/services/container.ts`.
6. **Tauri.** `cargo tauri init` in `app/`, keep `src-tauri/tauri.conf.json`, add the plugins listed in INTEGRATION.md, then finish the detached-panel route.
7. **Media.** Implement `JitsiMediaService` against `app/src/services/media.ts`.

## Parity gaps (prototype has it, app does not yet)

| Area | Prototype location | Notes |
| --- | --- | --- |
| Onboarding (7 steps) | `obData()` | Instance → discover → account → join/apply → workspace (with mini layout previews) → audio → start |
| Calendar week/day hour grid | `v_calendar()` week branch | App renders week/day as agenda |
| Forum thread detail + reply | `c_forum()` | App lists threads only |
| Blog post reader | `c_blog()` | App renders the channel page only |
| Message threads (inline replies), pins panel, typing indicator, simulated replies | `chatView()` | App has replies, reactions, pins, edit/delete, search |
| Ops phase stepper, readiness stats, squad table | `v_opsOverview()` | App has phase selector + squads |
| Admin: groups, bans list, emotes, levels, nickname editing | `v_admin()` | App has members, roles, channels, applications, log, templates, danger zone |
| Discover detail: rules, affiliations, inline application | `v_discover()` | App has search, filters, instances, connect, join/apply |
| Notification popover filters + grouping chips | `notifData()` | App groups by kind; add filter chips |
| Connection simulator popover | `popData()` conn | App: `__muster.setConnection()` in the console |
| Preferences: accent swatches, notification toggles, shortcut capture by key press | `modalData()` prefs | App edits shortcuts as text |

## Rules worth keeping

- Panels never own communication sessions (`app/src/stores/sessionStore.ts`).
- One implementation per module; presets are data.
- UI never imports mocks (enforced by ESLint); data comes through query hooks.
- Destructive admin actions need explicit confirmation (typed name for ban, transfer, delete).
- Hostnames are always visible where ownership matters; never imply a central operator.
- External streams are labelled as public on their platform.
