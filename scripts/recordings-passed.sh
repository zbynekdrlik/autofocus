#!/bin/bash
# For the release job: did these very sources pass the recordings (scripts/recordings.sh)? The result
# is on the tree, and the merge commit of a pull request has the tree of the branch that was played.
set -euo pipefail

tree="$(git rev-parse 'HEAD^{tree}')"
if [ -n "$(git ls-remote origin refs/notes/recordings)" ]; then
  git fetch --quiet origin refs/notes/recordings:refs/notes/recordings
  # A tree without a note is told below. # airuleset:script-ok
  note="$(git notes --ref recordings show "$tree" 2>/dev/null || true)"
  echo "$note"
  if [ "$(head -n 1 <<<"$note")" = passed ]; then
    exit 0
  fi
fi
echo "the recordings have not passed for the tree $tree: run scripts/recordings.sh on dev1 on a pushed commit with it, then start this job again" >&2
exit 1
