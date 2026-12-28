#!/bin/bash
# Plays all clips of real services through this commit and notes the result in the repository, on the
# tree of the commit (git notes, refs/notes/recordings). The release job refuses sources without a
# passed one. The clips are on dev1 only (issue #31).
set -euo pipefail
cd "$(dirname "$0")/.."

if [ -n "$(git status --porcelain)" ]; then
  echo "commit first: the result is for a commit" >&2
  exit 2
fi
commit="$(git rev-parse HEAD)"
tree="$(git rev-parse 'HEAD^{tree}')"
git fetch --quiet origin
if [ -z "$(git branch --remotes --contains "$commit")" ]; then
  echo "push first: GitHub does not know $commit" >&2
  exit 2
fi

cargo build --profile replay --locked -p af-replay
log="$(mktemp)"
trap 'rm -f "$log"' EXIT
result=0
nice target/replay/af-replay run --jobs "${JOBS:-3}" | tee "$log" || result=$?
# The note is about the tree that was played.
if [ -n "$(git status --porcelain)" ] || [ "$(git rev-parse HEAD)" != "$commit" ]; then
  echo "the sources have changed meanwhile, nothing is noted: play again" >&2
  exit 2
fi
verdict=passed
[ "$result" -eq 0 ] || verdict=failed

if [ -n "$(git ls-remote origin refs/notes/recordings)" ]; then
  git fetch --quiet origin refs/notes/recordings:refs/notes/recordings
fi
{
  echo "$verdict"
  echo "commit $commit, $(date -u +%Y-%m-%dT%H:%MZ)"
  cut -c 1-160 "$log"
} | git notes --ref recordings add -f -F - "$tree"
git push --quiet origin refs/notes/recordings
echo "$verdict, noted for the tree $tree"
exit "$result"
