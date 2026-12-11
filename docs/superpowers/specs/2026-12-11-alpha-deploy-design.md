# Weekend alpha: deployable server + web client, Windows desktop alpha — design (short)

## Intent

Ian wants to test Muster over the weekend (from 2026-12-12) the way members would use it: a real
server on a **new VPS**, the **web client served by that server**, and, if possible, an **unsigned
Windows alpha** of the desktop client. Afterwards, time permitting, wire DMs and notifications.

## Decisions (Ian, 2026-12-11)

- Server on a separate new VPS (not the indexer's Linode).
- Web client baked into the server image, served on the server's own origin.
- Windows: unsigned Tauri installer built by CI and attached to the release; testers accept the
  SmartScreen "unknown publisher" prompt.
- Order: packaging first, then DMs and notifications.

## Approaches considered

- Web client: **inside the image** (picked) vs a separate static bundle behind Caddy (more moving parts).
- VPS: **a `deploy/vps/` bundle like `deploy/indexer/`** (PostgreSQL + Muster + Caddy, one
  `docker compose up -d`) vs the bare-metal `install.sh` (needs a proxy set up by hand). The bundle
  wins for a weekend: automatic HTTPS, same shape Ian already used for the indexer.
- Windows build: **a `windows-latest` job in the release workflow** vs cross-compiling from Linux
  (experimental for Tauri, no MSVC). Native runner is the supported path.

## Design

1. **Image ships the web client.** `server/Dockerfile` gains a `web` stage (Node 22) that builds
   `app/` with `VITE_API_MODE=http` from a named build context `app` (buildx `build-contexts`), and
   the runtime stage copies `dist/` to `/usr/share/muster/web` with `ENV MUSTER_WEB_ROOT=` pointing
   there. Operators can unset it to serve the API only. The release workflow passes the context.
2. **`deploy/vps/`** bundle: `compose.yml` (postgres:19; `muster` from the image with
   `network_mode: host` as in `deploy/compose.yml`, so media UDP works; `caddy:2` on host
   networking), `Caddyfile` (`{$MUSTER_DOMAIN}` → `127.0.0.1:8781`, ACME e-mail), `.env.example`
   (domain, e-mail, Postgres password, announced IP for voice, optional `MUSTER_DISCOVERY_INDEXERS`),
   and `README.md`: firewall (22, 80, 443 tcp+udp, 40000–40999/udp), DNS, first admin account
   (`muster-server --create-admin` via `docker compose run`), opening registration or invites.
   Packaged as `muster-vps-deploy-<version>.tar.gz` in the release, like the indexer bundle.
3. **Windows alpha.** A `desktop-windows` job in `release.yml` on `windows-latest`: Node 22 + the
   Rust toolchain, `npm ci`, `VITE_API_MODE=http npm run tauri build -- --bundles nsis`, uploading the
   `.exe` installer; the release job attaches it as `Muster-<version>-alpha-windows-x64-setup.exe`.
   Runs on PRs that touch the release files or `app/src-tauri/**` (build only) and on tags.
   The desktop client has no home server; the tester adds the server's address in the app. Any
   gap found on that path (Windows-only) is fixed only if it blocks signing in and chatting.
4. **Release `v0.2.0`** once the above and PR #121 are merged (Ian says when to tag).

## Non-goals

- Code signing, auto-update, macOS/Linux desktop packages, voice in the client this weekend.

## Testing

- CI builds the image (with the web client) and the Windows installer on the PR; nothing published.
- Locally: `npm run build` in live mode; the dev server with `MUSTER_WEB_ROOT=app/dist` serves the
  client, sign in and send a message in the browser (same-origin path, no `VITE_MUSTER_SERVER`).
- The `deploy/vps` compose file is YAML-checked; the real check is Ian's VPS on the weekend.
- I can't run the Windows installer here; CI proves it builds, Ian's first launch proves it runs.
