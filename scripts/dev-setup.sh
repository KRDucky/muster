#!/usr/bin/env bash
source "$(dirname -- "${BASH_SOURCE[0]}")/dev-common.sh"

for tool in rustup node npm openssl docker; do
    command -v "$tool" >/dev/null || die "Missing required tool: $tool"
done
choose_docker

umask 077
if [[ ! -f deploy/.env ]]; then
    # Never silently generate credentials for an existing database.
    if "${DOCKER[@]}" volume inspect muster-dev_postgres-data >/dev/null 2>&1; then
        die "Existing PostgreSQL volume found. Restore deploy/.env before continuing."
    fi
    if "${DOCKER[@]}" container inspect muster-postgres-dev >/dev/null 2>&1; then
        die "Existing PostgreSQL container found. Restore deploy/.env before continuing."
    fi
    printf 'POSTGRES_PASSWORD=%s\n' "$(openssl rand -hex 24)" > deploy/.env
fi

if [[ ! -f server/.env ]]; then
    password="$(sed -n 's/^POSTGRES_PASSWORD=//p' deploy/.env)"
    [[ "$password" =~ ^[a-zA-Z0-9_-]+$ ]] || die "Set server/.env manually for non-simple database passwords."
    sed "s/CHANGE_ME/$password/g" server/.env.example > server/.env
fi
chmod 600 deploy/.env server/.env
mkdir -p server/data/media
compose up -d --wait
(cd server && rustup show && cargo build --locked)
(cd app && npm ci)
printf '\nSetup complete. Run bash scripts/dev-start.sh\n'
