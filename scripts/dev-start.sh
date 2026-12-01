#!/usr/bin/env bash
source "$(dirname -- "${BASH_SOURCE[0]}")/dev-common.sh"

[[ -f deploy/.env && -f server/.env ]] || die "Run bash scripts/dev-setup.sh first."
choose_docker
compose up -d --wait

# Keep processes in the foreground so Ctrl+C shuts down the dev session.
(cd server && exec cargo run --locked) &
backend=$!
(cd app && exec npm run dev -- --host 127.0.0.1) &
frontend=$!
cleanup() {
    kill -TERM "$backend" "$frontend" 2>/dev/null || true
    wait "$backend" "$frontend" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
wait -n "$backend" "$frontend"
