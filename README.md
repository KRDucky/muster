# Muster — source repository

This repository holds everything needed to keep developing Muster outside Claude Design.

| Folder | What it is | Runs today? |
| --- | --- | --- |
| [`prototype/`](prototype/) | **Faithful port of the approved prototype** to plain React 18 + Vite. Same template, same logic, same mock data, no Claude Design runtime. This is the behavioural and visual reference. | Yes. Smoke-tested in a browser (see below). `npm install && npm run dev` |
| [`app/`](app/) | **Production foundation**: React + strict TypeScript + Vite + Dockview + Zustand + TanStack Query + Radix + Tiptap + Lucide, with typed service contracts, mock adapters and a Tauri bridge. | Written, **not yet compiled**. Start by running `npm install && npm run typecheck && npm test` and fixing what the toolchain reports. |
| [`design-source/`](design-source/) | The original Claude Design files (`*.dc.html` + `support.js` runtime). Kept for provenance and so the converter can be re-run. | Opens in a browser as-is |
| [`docs/`](docs/) | Handoff documentation (start with `HANDOFF.md`) | — |

## Quick start

```bash
# 1. Run the reference prototype exactly as approved
cd prototype && npm install && npm run dev        # http://localhost:5173 (design system: /design-system.html)

# 2. Work on the production app
cd app && npm install && npm run typecheck && npm test && npm run dev
```

No-install check: `prototype/smoke-test.html` loads the ported sources with React + Babel from a CDN. Open it from any static server (e.g. `npx serve prototype`).

## Documentation

| Doc | Contents |
| --- | --- |
| [`docs/HANDOFF.md`](docs/HANDOFF.md) | What to do next, in order; how the two codebases relate; migration plan prototype → app |
| [`docs/PROTOTYPE-PORT.md`](docs/PROTOTYPE-PORT.md) | How the port was made, file map with line numbers (tokens, presets, registry, mock data, logic), converter usage, reproduction steps |
| [`docs/LAYOUT-ENGINE.md`](docs/LAYOUT-ENGINE.md) | The prototype's custom docking engine: data model, geometry, drag/drop zones, resize, float, persistence; and how it maps to Dockview |
| [`docs/FEATURES.md`](docs/FEATURES.md) | Implemented frontend behaviour vs simulated backend, for both codebases |
| [`docs/DEPENDENCIES.md`](docs/DEPENDENCIES.md) | Dependencies and licences for both codebases, fonts and icons |
| [`app/docs/*`](app/docs/) | Production architecture, decisions, backend/Jitsi/Tauri integration contracts, design tokens |

## Licence and Community Edition

Muster is free software under the [GNU AGPL, version 3 or later](LICENSE). It
comes with no warranty.

- [Community Edition charter](COMMUNITY_EDITION.md): the free, self-hosted Muster is always the complete one, whoever runs the project
- [Contributing](CONTRIBUTING.md): sign off your commits (DCO); there is no CLA
- [Governance](GOVERNANCE.md), [name and logo](TRADEMARKS.md), [copyright](COPYRIGHT.md)

If you run a **modified** Muster for other people, set `MUSTER_SOURCE_URL` to where they can get your version's source ([deployment guide](docs/backend/DEPLOYMENT.md#modified-versions)).
