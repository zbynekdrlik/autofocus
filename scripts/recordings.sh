#!/bin/bash
# Plays all clips of real services through this commit and sets its status `recordings`.
# The release job refuses a commit without a green one. The clips are on dev1 only (issue #31).
set -euo pipefail
cd "$(dirname "$0")/.."

if [ -n "$(git status --porcelain)" ]; then
  echo "commit first: the status is for a commit" >&2
  exit 2
fi
commit="$(git rev-parse HEAD)"
tree="$(git rev-parse 'HEAD^{tree}')"
git fetch --quiet origin
if [ -z "$(git branch --remotes --contains "$commit")" ]; then
  echo "push first: GitHub does not know $commit" >&2
  exit 2
fi
repo="$(gh repo view --json nameWithOwner --jq .nameWithOwner)"

told=""
tell() {
  gh api "repos/$repo/statuses/$commit" -f context=recordings -f state="$1" \
    -f description="$2; tree $tree" --silent
  told="$1"
}
# Whatever ends this early leaves a status that says so.
trap '[ "$told" = success ] || [ "$told" = failure ] || tell error "it broke off"' EXIT

tell pending "playing"
cargo build --profile replay --locked -p af-replay
log="$(mktemp)"
result=0
nice target/replay/af-replay run --jobs "${JOBS:-3}" | tee "$log" || result=$?
summary="$(tail -n 1 "$log" | cut -c 1-80)"
rm -f "$log"
if [ "$result" -eq 0 ]; then
  tell success "$summary"
else
  tell failure "$summary"
fi
exit "$result"
