# Muster prototype v3 (React + Vite)

A runnable port of the approved Muster v3 designs:
- `index.html`: the client (web and desktop builds; switch in Settings › Appearance)
- `admin.html`: the server admin pages served at `/admin`

Everything runs on mock data, and nothing reaches a server. Treat it as a behaviour and layout reference for the
production app in `../app`, not as its architecture. The decisions, screen map, API notes and build order are in
`../docs/v2/DESIGN-HANDOFF-V3.md`.

## Run

```bash
npm install
npm run dev             # http://localhost:5173/ (client), http://localhost:5173/admin.html (admin)
npm run build           # dist/
npm run build:offline   # dist-offline/index.html and admin.html: single files that open from disk, no server
```

Requires Node 20.19 or later (Vite 8).

Fonts (Geist, Geist Mono) and icons (Lucide 0.469 through `<mu-icon>`) are bundled, so nothing loads from the network.

## How it was made

The design files are `../design-source/v2/*.dc.html`. Each page was converted with
`tools/convert-dc.mjs`, the converter `../prototype` uses for v1 (see `../docs/PROTOTYPE-PORT.md`):

| File | What it is |
| --- | --- |
| `src/muster/MusterTemplate.jsx`, `src/admin/AdminTemplate.jsx` | The template as JSX |
| `src/muster/Muster.jsx`, `src/admin/Admin.jsx` | The design's logic class, verbatim, extending `React.Component` |
| `src/*/…css` | Theme tokens, resets, and generated `:hover`/`:focus` classes |

`tools/patch-generated.mjs` then points the cross-page links at `index.html` and `admin.html`. After editing a design
file, `npm run convert` regenerates the JSX and overwrites any hand edits under `src/muster` and `src/admin`.

## Prototype-only controls (do not ship)

- **Profile menu › View as role:** shows a community as owner, admin, moderator, officer or member.
- **Settings › Appearance › Build:** switches between the desktop and web builds.
- **"Prototype" rows in dialogs:** simulate server answers (errors, 404s, approval, OBS, network drops).
- **Preferences:** kept in `localStorage` under `muster.proto.v3`. Clear it to see onboarding again.
