#!/usr/bin/env bash
source "$(dirname -- "${BASH_SOURCE[0]}")/dev-common.sh"

[[ -f deploy/.env ]] || die "Missing deploy/.env"
choose_docker
compose stop
printf 'Database stopped; data retained. Stop dev-start.sh with Ctrl+C in its terminal.\n'
