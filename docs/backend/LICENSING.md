# Dependency licensing

Muster is AGPL-3.0-or-later (`COPYRIGHT.md`). Everything in the build must be
compatible with that, and nothing may stop people self-hosting, modifying,
forking or redistributing it (`COMMUNITY_EDITION.md`). Dependency choices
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
own files, which Muster uses unmodified, and it is compatible with the AGPL. Any change to
those files would have to be published under MPL-2.0. No other MPL crate is
allowed without its own decision.

- A crate offered under a choice of licences passes if any option is allowed.
  `r-efi`, for example, is `MIT OR Apache-2.0 OR LGPL-2.1-or-later`.
- Source-available and proprietary licences (SSPL, BUSL and the like) are never
  allowed. GPL-2.0-only is incompatible with the AGPL.
- Other copyleft licences (GPL-3.0, AGPL-3.0, LGPL, MPL) are now legally
  compatible, but stay off the list: allowing one is a separate decision.
- Adding a licence to `deny.toml` is an architectural decision: record it in
  Weft first, with the crate that needs it and why no permissive alternative works.

Security advisories are a separate gate: `cargo audit --deny warnings`.
[`server/.cargo/audit.toml`](../../server/.cargo/audit.toml) ignores exactly
two "unmaintained" notices on crates mediasoup needs at compile time only
(same decision); revisit them on each mediasoup upgrade.

## Approved ActivityPub exception (2026-12-24)

The owner approved a narrow exception for the Lemmy
`activitypub_federation` crate (AGPL-3.0) in Weft decision
`a2b0ca65-f886-4fcd-a7dc-c9275e7230f4`. The crate's federation machinery is
preferred to implementing signature formats and delivery protocols ourselves.
This does not change the general allowlist. The exception must be added to
`server/deny.toml` in the same change that pins and locks the dependency, after
reviewing its release, transitive licences and advisories. The read-only
discovery preview introduces no new dependency and does not need the exception
in the build yet.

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
