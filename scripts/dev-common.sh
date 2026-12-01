#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

die() { printf '%s\n' "$*" >&2; exit 1; }

choose_docker() {
    if docker info >/dev/null 2>&1; then
        DOCKER=(docker)
    elif command -v sudo >/dev/null && sudo docker info >/dev/null; then
        DOCKER=(sudo docker)
    else
        die "Docker is unavailable. Start your Docker daemon first."
    fi
    "${DOCKER[@]}" compose version >/dev/null
}

compose() {
    "${DOCKER[@]}" compose --env-file "$ROOT/deploy/.env" -f "$ROOT/deploy/compose.dev.yml" "$@"
}
