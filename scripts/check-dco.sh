#!/usr/bin/env bash
# Checks that every commit in BASE..HEAD is certified under the DCO
# (CONTRIBUTING.md). A sign-off in the pull request description (PR_BODY)
# covers them all. Usage: scripts/check-dco.sh BASE HEAD
set -euo pipefail
base=${1:?BASE commit}
head=${2:?HEAD commit}

# Prints the addresses of the people who signed off the text on stdin.
# AI tools and bots cannot certify, and the template's example is not a name.
signers() {
  tr -d '\r' |
    sed -nE 's/^Signed-off-by: +[^<>]*[^<> ] +<([^<>@ ]+@[^<>@ ]+)> *$/\1/Ip' |
    tr '[:upper:]' '[:lower:]' |
    grep -vE '^(noreply@(anthropic|openai)\.com|you@example\.com)$|\[bot\]@' || true
}

# HTML comments hold the template's example line.
body=$(printf '%s' "${PR_BODY:-}" | perl -0pe 's/<!--.*?(-->|\z)//gs')
if [ -n "$(printf '%s\n' "$body" | signers)" ]; then
  echo "Certified for the whole pull request, in its description."
  exit 0
fi

failed=0
commits=$(git rev-list --no-merges "$base..$head")
for commit in $commits; do
  author=$(git show -s --format=%ae "$commit" | tr '[:upper:]' '[:lower:]')
  signed=$(git show -s --format=%B "$commit" | signers)
  case "$author" in
    # A tool's commit needs any person's sign-off; Dependabot's version bumps need none.
    *dependabot\[bot\]@users.noreply.github.com) continue ;;
    noreply@anthropic.com | noreply@openai.com | *\[bot\]@*) [ -n "$signed" ] && continue ;;
    *) printf '%s\n' "$signed" | grep -qxF "$author" && continue ;;
  esac
  echo "Not signed off by its author: $(git show -s --format='%h %s (%an <%ae>)' "$commit")"
  failed=1
done
if [ "$failed" = 1 ]; then
  echo
  echo "Add 'Signed-off-by: Your Name <you@example.com>' to each commit (git commit -s)"
  echo "or to the pull request description. See CONTRIBUTING.md."
  exit 1
fi
echo "Every commit is signed off."
