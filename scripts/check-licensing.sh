#!/usr/bin/env bash
# Checks that Muster is still wholly AGPL-3.0-or-later and that the documents
# protecting the Community Edition are in place (COMMUNITY_EDITION.md).
set -euo pipefail
cd "$(dirname "$0")/.."
spdx=AGPL-3.0-or-later
failed=0
fail() { echo "FAIL: $*"; failed=1; }

# The FSF's text, unmodified, and the copy shipped with the web and desktop clients.
sha=0d96a4ff68ad6d4b6f1f30f713b18d5184912ba8dd389f86aa7710db079abcb0
for file in LICENSE app/public/LICENSE.txt; do
  [ "$(sha256sum < "$file" | cut -d' ' -f1)" = "$sha" ] || fail "$file is not the exact AGPL-3.0 text"
done

for file in COPYRIGHT.md COMMUNITY_EDITION.md CONTRIBUTING.md GOVERNANCE.md TRADEMARKS.md DCO; do
  [ -s "$file" ] || fail "$file is missing"
done

while IFS= read -r file; do
  jq -e --arg spdx "$spdx" '.license == $spdx' "$file" > /dev/null || fail "$file does not say $spdx"
done < <(git ls-files '*package.json')
while IFS= read -r file; do
  grep -q '^\[package\]' "$file" || continue
  grep -qxF "license = \"$spdx\"" "$file" || fail "$file does not say $spdx"
done < <(git ls-files '*Cargo.toml')
grep -qF "org.opencontainers.image.licenses=$spdx" server/Dockerfile || fail "server/Dockerfile does not say $spdx"

# A second licence file inside the tree is how closed "enterprise" code starts.
while IFS= read -r file; do
  case "$file" in LICENSE | app/public/LICENSE.txt | docs/backend/LICENSING.md | .github/workflows/licensing.yml | scripts/check-licensing.sh) ;;
    *) fail "$file: unexpected licence file; third-party code needs an entry here and in COPYRIGHT.md" ;;
  esac
done < <(git ls-files | grep -iE '(^|/)[^/]*(licen[cs]|eula)[^/]*$')
if git ls-files | grep -iE '(^|/)(ee|enterprise)/'; then
  fail "separate enterprise code is not allowed (COMMUNITY_EDITION.md, section 5)"
fi

[ "$failed" = 0 ] && echo "Licensing is consistent: $spdx."
exit "$failed"
