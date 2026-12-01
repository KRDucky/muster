#!/usr/bin/env bash
source "$(dirname -- "${BASH_SOURCE[0]}")/dev-common.sh"

(
    cd server
    cargo fmt --all -- --check
    cargo check --locked
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked
    cargo audit --deny warnings
)
(
    cd app
    npm run typecheck
    npm run test
    npm run build
    npm audit --audit-level=low
)
printf '\nCore checks passed. Database integration tests run separately in CI.\n'
