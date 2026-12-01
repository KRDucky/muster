#!/usr/bin/env bash
source "$(dirname -- "${BASH_SOURCE[0]}")/dev-common.sh"
[[ -f server/.env ]] || die "Run bash scripts/dev-setup.sh first."
cd server
cargo build --locked
read -r -p "Administrator username: " username </dev/tty
read -r -s -p "Password (minimum 15 characters): " password </dev/tty
printf '\n' >&2
read -r -s -p "Confirm password: " confirmation </dev/tty
printf '\n' >&2
[[ "$password" == "$confirmation" ]] || die "Passwords do not match."
printf '%s\n%s\n' "$username" "$password" | target/debug/muster-server create-admin
unset password confirmation
