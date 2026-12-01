#!/usr/bin/env bash
source "$(dirname -- "${BASH_SOURCE[0]}")/dev-common.sh"

[[ -f deploy/.env && -f server/.env ]] || die "Run bash scripts/dev-setup.sh first."
choose_docker
compose up -d --wait

# Keep processes in the foreground so Ctrl+C shuts down the dev session.
(cd server && cargo build --locked)
[[ -x app/node_modules/.bin/vite ]] || die "Run bash scripts/dev-setup.sh first."
(cd server && exec target/debug/muster-server) &
backend=$!
(cd app && exec node node_modules/vite/bin/vite.js --host 127.0.0.1 --strictPort) &
frontend=$!
cleanup() {
    kill -TERM "$backend" "$frontend" 2>/dev/null || true
    wait "$backend" "$frontend" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
wait -n "$backend" "$frontend"
