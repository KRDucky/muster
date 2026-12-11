# Weekend alpha deploy — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One release (v0.2.0) gives Ian a server image that serves the web client, a `deploy/vps/` bundle for a fresh VPS, and an unsigned Windows alpha installer.

**Architecture:** The Dockerfile gains a Node stage that builds `app/` from a named build context; the runtime image sets `MUSTER_WEB_ROOT`. A new `deploy/vps/` bundle mirrors `deploy/indexer/` with Caddy on host networking. The release workflow passes the `app` context, packages the VPS bundle, and gains a `windows-latest` job that runs `tauri build` (NSIS) and hands the installer to the release job.

**Tech Stack:** Docker buildx, GitHub Actions, Caddy 2, PostgreSQL 19, Node 22, Tauri 2, Rust 1.100.1.

**Spec:** `docs/superpowers/specs/2026-12-11-alpha-deploy-design.md`

## Global Constraints

- Web client in the image at `/usr/share/muster/web`, built with `VITE_API_MODE=http` and no `VITE_MUSTER_SERVER` (same origin); `ENV MUSTER_WEB_ROOT=/usr/share/muster/web`.
- Bundle `deploy/vps/` released as `muster-vps-deploy-<version>.tar.gz` (+ `.sha256`), `MUSTER_VERSION` pinned, like the indexer bundle.
- Windows asset name: `Muster-<version>-alpha-windows-x64-setup.exe` (+ `.sha256`); unsigned; NSIS only.
- Nothing is published except on a `v*` tag; PRs that touch the release files build everything and publish nothing.
- Never run `docker`/`docker compose` locally (host rule): Docker builds are proven by CI, compose files by YAML parse.
- Commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Client CI gates: typecheck, vitest, build, npm audit.

## Review Focus

1. The served client must talk to the origin it was loaded from: a stray `VITE_MUSTER_SERVER` (from a `.env` file copied into the build) would point every tester at the wrong server. Pinned in Task 1 (build context excludes `.env*`, and a CI step greps `dist/` for `127.0.0.1:8781`).
2. Caddy and Muster both on the host network: Caddy must not take Muster's port and Muster must stay on loopback (`MUSTER_BIND=127.0.0.1:8781`). Pinned in Task 2 (compose sets it explicitly; README never tells anyone to open 8781).
3. Voice later needs `MUSTER_MEDIA_ANNOUNCED_ADDRESS` = the VPS public IP; empty breaks calls only when voice is used. Pinned in Task 2 (`.env.example` has it with a comment, README step).
4. Windows build must not need secrets and must work without the icon set being regenerated in CI. Pinned in Task 3 (icons committed; job uses only `GITHUB_TOKEN`-free steps).
5. A tester on the desktop app has no home server: they must find "Connect by address". Pinned in Task 3 (`deploy/vps/README.md` "Testers" section names Discover → Connect by address).

---

### Task 1: Web client in the server image

**Files:** Modify `server/Dockerfile`, `.github/workflows/release.yml` (both build steps get `build-contexts: app=app`; `app/**` is not added to PR path triggers — Task 3 adds `app/src-tauri/**`), `docs/backend/DEPLOYMENT.md` (the web-client paragraph: the image includes it; set `MUSTER_WEB_ROOT=` empty to serve only the API). Create `app/.dockerignore` (`node_modules`, `dist`, `.env*`, `src-tauri/target`).

- [ ] **Step 1:** `web` stage: `FROM node:22-bookworm-slim AS web`, `WORKDIR /app`, `COPY --from=app package.json package-lock.json ./`, `RUN npm ci`, `COPY --from=app . .`, `RUN VITE_API_MODE=http npm run build`, then `RUN ! grep -rq "127.0.0.1:8781" dist` (Review Focus 1). Runtime stage: `COPY --from=web /app/dist /usr/share/muster/web` and `ENV MUSTER_WEB_ROOT=/usr/share/muster/web`. The `binaries` target must not depend on `web` (tarball builds stay as fast as now).
- [ ] **Step 2:** Local proof of the same build: `cd app && VITE_API_MODE=http npm run build && ! grep -rq "127.0.0.1:8781" dist`, then the dev server with `MUSTER_WEB_ROOT=$PWD/app/dist` serves `/` (200, `text/html`) and a client route like `/c/x` (200, index.html), and signing in as alice and sending a message works in the browser at `http://127.0.0.1:8781/`. Expected: all pass; evidence screenshot to `/mnt/tank/claude-vms/artifacts/muster-alpha/`.
- [ ] **Step 3:** Commit `feat(release): ship the web client in the server image`.

### Task 2: `deploy/vps/` bundle

**Files:** Create `deploy/vps/compose.yml`, `deploy/vps/Caddyfile`, `deploy/vps/.env.example`, `deploy/vps/README.md`. Modify `.github/workflows/release.yml` (package step like the indexer bundle; `deploy/vps/**` in PR paths), `docs/backend/DEPLOYMENT.md` (one paragraph linking the bundle, beside the indexer one).

- [ ] **Step 1:** `compose.yml`: `postgres:19` (database/user `muster`, volume, healthcheck, **not** published); `muster` = image `ghcr.io/krducky/muster-server:${MUSTER_VERSION:-latest}`, `network_mode: host`, env as in `deploy/compose.yml` with `MUSTER_BIND: 127.0.0.1:8781`, `MUSTER_PUBLIC_URL: https://${MUSTER_DOMAIN}`, `MUSTER_TRUSTED_PROXIES: 127.0.0.1,::1`, media env, `MUSTER_DISCOVERY_INDEXERS: ${MUSTER_DISCOVERY_INDEXERS:-}`, media volume. Because Muster uses host networking, PostgreSQL publishes `127.0.0.1:5432` only (as `deploy/compose.yml` does). `caddy` = `caddy:2`, `network_mode: host`, Caddyfile + data/config volumes, env `MUSTER_DOMAIN`, `ACME_EMAIL`.
- [ ] **Step 2:** `Caddyfile`: global `email {$ACME_EMAIL}`; `{$MUSTER_DOMAIN} { reverse_proxy 127.0.0.1:8781 }` (WebSockets pass through by default).
- [ ] **Step 3:** `.env.example`: `MUSTER_DOMAIN`, `ACME_EMAIL`, `POSTGRES_PASSWORD`, `MUSTER_MEDIA_ANNOUNCED_ADDRESS` (VPS public IPv4, comment: needed for voice), `MUSTER_DISCOVERY_INDEXERS=https://index.servebeer.xyz` commented, `MUSTER_VERSION`.
- [ ] **Step 4:** `README.md`: machine (Debian/Ubuntu, ≥2 GB, Docker), firewall (`22/tcp 80/tcp 443/tcp 443/udp 40000:40999/udp`; Docker-published ports bypass ufw note; 8781 never opened), DNS A record, install (download bundle, `.env`, `docker compose up -d`), first admin (`docker compose run --rm muster create-admin`), letting testers in (registration policy / invites in the admin page — check `docs/backend/API.md` registration section for the exact admin path), **Testers** section (web: open `https://<domain>`; Windows: install the alpha, Discover → Connect by address → `https://<domain>` → sign in; SmartScreen "More info → Run anyway"), listing in an indexer, upgrades, backups, logs.
- [ ] **Step 5:** Verify: YAML parse of `deploy/vps/compose.yml` lists services `postgres`, `muster`, `caddy`; `grep -c 8781 deploy/vps/README.md` shows it only in the "never open" note. Release package step mirrors the indexer one (`sed` pins `MUSTER_VERSION`).
- [ ] **Step 6:** Commit `feat(deploy): one-machine VPS bundle for a server with HTTPS`.

### Task 3: Windows alpha installer

**Files:** Create `app/src-tauri/icons/` (generated), `scripts/make-icon.py` (writes a 1024×1024 PNG: Muster accent background, white "M"; reads the accent from `app/src/styles` if found, else `#3A7BD5`). Modify `app/src-tauri/tauri.conf.json` (`bundle.icon` lists the generated `32x32.png`, `128x128.png`, `icon.icns`, `icon.ico`; tray keeps `icons/icon.png`; `bundle.targets` stays `all`), `.github/workflows/release.yml` (job `desktop-windows`; release job downloads it; `app/src-tauri/**` in PR paths).

- [ ] **Step 1:** `python3 scripts/make-icon.py /mnt/…/scratch/icon.png && cd app && npx tauri icon <that png>` → `app/src-tauri/icons/` contains `icon.png`, `icon.ico`, `32x32.png`, `128x128.png`. Expected: files exist.
- [ ] **Step 2:** Job `desktop-windows` (`runs-on: windows-latest`): checkout; `actions/setup-node` 22 with npm cache on `app/package-lock.json`; `dtolnay/rust-toolchain` 1.100.1 (pin; no `rust-toolchain.toml` in `app/src-tauri`); `Swatinem/rust-cache` on `app/src-tauri`; `npm ci` in `app`; `npx tauri build --bundles nsis` with env `VITE_API_MODE=http`; rename the produced `app/src-tauri/target/release/bundle/nsis/*-setup.exe` to `Muster-<version>-alpha-windows-x64-setup.exe` (version from the tag, else `dev-<sha12>`), write `.sha256`, upload artifact `desktop-windows`. Release job `needs` it and adds both files to the draft.
- [ ] **Step 3:** Verify locally what can be: `actionlint` if installed, else YAML parse of `release.yml`; `cd app && npm run typecheck && npm run test && npm run build`. Real proof is the PR run of `desktop-windows` (Expected: green, artifact present, size > 1 MB).
- [ ] **Step 4:** Commit `feat(release): unsigned Windows alpha installer`; push, open the PR, watch CI. Fix CI failures (each one a ledgered ruling).
