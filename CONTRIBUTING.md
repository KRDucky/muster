# Contributing to Muster

Thank you for helping. Report security problems privately
([`SECURITY.md`](SECURITY.md)), never in a public issue or pull request.

## Licence of your contribution

You keep your copyright. By contributing you license your work under
**AGPL-3.0-or-later**, the same terms everyone receives Muster under. There is no
CLA and no copyright assignment, on purpose: nobody, the founder and any future
owner included, gets a special right to make your work proprietary. See the
[Community Edition charter](COMMUNITY_EDITION.md).

## Sign your work (DCO)

Every contribution is certified under the
[Developer Certificate of Origin 1.1](DCO): you wrote it, or have the right to
submit it under Muster's licence. Certify with a line in each commit message,
using a name and email address you can be reached at:

```
Signed-off-by: Your Name <you@example.com>
```

`git commit -s` adds it. For commits already made:
`git rebase --signoff origin/main`, then push with `--force-with-lease`.

You can instead put the same line in the pull request description, which
certifies every commit in it. Whoever merges then keeps the line in the merge
or squash commit message, so the record stays in Git.

CI checks this on every pull request.

### AI-assisted work

It is welcome. An AI tool cannot certify anything, so the person submitting the
work reads it, takes responsibility for it and signs off under their own name.
Keep `Co-Authored-By` lines for the tool; they do not count as a sign-off.

## Before you open a pull request

- Server: `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`
  and `cargo test --locked` in `server/`.
- Client: `npm run typecheck`, `npm test` and `npm run build` in `app/`.
- Licensing: `scripts/check-licensing.sh`.
- New dependencies must fit
  [`docs/backend/LICENSING.md`](docs/backend/LICENSING.md).
- New features belong in the one public build. Nothing may need a licence key,
  and no core function may need a service only one company runs.
