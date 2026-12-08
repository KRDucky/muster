# Dependency licensing

Muster is MIT-licensed (`LICENSE`). People must be able to self-host, modify,
fork and redistribute it without obligations beyond MIT's. Dependency choices
protect that.

## Rust crates linked into the server

Allowed: permissive licences only. The authoritative list is
[`server/deny.toml`](../../server/deny.toml), enforced in CI by
`cargo deny check licenses`. At the time of writing it allows MIT, MIT-0,
Apache-2.0 (also with the LLVM exception), BSD-2-Clause, BSD-3-Clause, BSL-1.0,
ISC, Zlib, Unicode-3.0, CC0-1.0, Unlicense, CDLA-Permissive-2.0 (Mozilla's
root certificate list) and 0BSD.

One crate has an exception (Weft decision "Server licence and audit policy
for mediasoup's dependencies", 2026-12-07): `async-oneshot`, a runtime
dependency of mediasoup, is MPL-2.0. MPL's copyleft covers only that crate's
own files, which Muster uses unmodified, so Muster stays MIT. Any change to
those files would have to be published under MPL-2.0. No other MPL crate is
allowed without its own decision.

- A crate offered under a choice of licences passes if any option is allowed.
  `r-efi`, for example, is `MIT OR Apache-2.0 OR LGPL-2.1-or-later`.
- Copyleft licences (GPL, AGPL, LGPL-only, MPL-only, SSPL, EUPL) and
  source-available licences are not allowed in the server binary.
- Adding a licence to `deny.toml` is an architectural decision: record it in
  Weft first, with the crate that needs it and why no permissive alternative works.

Security advisories are a separate gate: `cargo audit --deny warnings`.
[`server/.cargo/audit.toml`](../../server/.cargo/audit.toml) ignores exactly
two "unmaintained" notices on crates mediasoup needs at compile time only
(same decision); revisit them on each mediasoup upgrade.

## Separate services

Components that run as their own process and talk to Muster over the network,
such as PostgreSQL, a media server, coturn or MediaMTX, are not linked into
Muster, so their licences do not change Muster's. Before one becomes part of a
documented deployment, record its licence and verify it against the upstream
repository, since licences can change between releases. Prefer OSI-approved
licences; never require a source-available or proprietary service for core
functionality.

## Frontend

`app/` and `prototype/` dependencies are documented in `docs/DEPENDENCIES.md`
and `app/docs/DEPENDENCIES.md`, owned by the frontend.
