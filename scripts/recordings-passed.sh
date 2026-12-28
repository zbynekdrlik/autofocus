#!/bin/bash
# For the release job: did these very sources pass the recordings (scripts/recordings.sh)? The merge
# commit of a pull request has the tree of the branch that was played, so its parents count too.
set -euo pipefail

tree="$(git rev-parse 'HEAD^{tree}')"
for commit in $(git rev-parse HEAD 'HEAD^@'); do
  # The newest one is the first.
  newest="$(gh api "repos/$GITHUB_REPOSITORY/commits/$commit/statuses" \
    --jq '[.[] | select(.context == "recordings")][0] | select(. != null) | "\(.state) \(.description)"')"
  echo "$commit: ${newest:-was not played}"
  case "$newest" in
    success*"tree $tree") exit 0 ;;
  esac
done
echo "the recordings have not passed for the tree $tree: run scripts/recordings.sh on dev1 on a pushed commit with it, then start this job again" >&2
exit 1
