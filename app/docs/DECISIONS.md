# Design decisions

| Decision | Rationale |
| --- | --- |
| No permanent server rail, channel sidebar or member list | Navigation is a module (Navigator), plus the community switcher, breadcrumbs and Ctrl+K. Users can dock it like anything else, or close it. |
| Persistent shell = title bar + voice bar only | The brief requires global controls to stay put. Everything else is replaceable. |
| Dockview | Mature, MIT, React bindings, floating + popout groups, serialisation. Avoids writing a docking engine (the HTML prototype's own engine is not reused). |
| Presets as data | Guarantees one implementation per panel and makes presets trivially testable. |
| One `channel` module for all channel types | Users open "a channel" and get the right purpose-built view. Avoids 16 near-identical modules in the library. |
| Session store separate from panels | Closing panels never disconnects voice, calls or streams. PiP is session-level for the same reason. |
| Edit mode gates customization controls | Default UI stays clean; drag handles, close buttons and dock targets only appear while customizing. Resizing stays available. |
| Plain CSS tokens instead of Tailwind | The design is token-driven with few component styles (~250 lines). Tailwind adds a build step and class noise without much gain here. Revisit if the component count grows a lot. |
| CSS `zoom` for interface scale | Scales Dockview's px-based sizing consistently. If WebKitGTK issues appear, switch to root `font-size` + rem tokens. |
| Hostnames in mono everywhere ownership matters | Makes it visible that communities live on independent instances. |
| Markdown + BBCode rendered then sanitised | Both are required; DOMPurify after rendering is the single security boundary. Raw HTML is disabled. |
| Typed-name confirmation for destructive admin actions | Ban, transfer and delete are irreversible or high impact. |
| Mock services with latency and failure injection | Keeps loading/error/offline states honest during development. |

## V2 integration (December 2026)

- **No federation.** Each server is independent with its own accounts, permissions and data. The client holds one connection and one account per server. Discovery uses optional, third-party indexers; direct connection by address never needs one.
- **Capability negotiation.** Servers advertise modules, limits and media backend. Disabled modules disappear from navigation, and open panels explain why instead of failing. Mapping lives in `types/capabilities.ts`.
- **Media backend independence.** `MediaService` stays SDK-free in the UI. The media engine is mediasoup inside the Muster server (decided 2026-12-07, replacing the earlier LiveKit and Mumble candidates; `docs/backend/MEDIA.md`), and P2P WebRTC the path for private calls. No premium audio tiers: every Opus profile is available up to the server's limit.
- **Module metadata split from components** (`features/workspaces/modules.ts` vs `registry.tsx`). This removes the import cycle actions → layout → registry → panels → actions.
- **Layout persistence is pinned to the loaded workspace** (`features/workspaces/persistence.ts`), so rapid switching can never save one workspace's layout into another.
- **Document drafts are persisted** (`stores/documentDraftStore.ts`). A stale base revision raises a conflict instead of overwriting.
- **No compiled output in `src/`.** `tsc` runs with `noEmit`, because Vite resolves `.js` before `.ts` and stale compiled files were shadowing the sources.
