#!/usr/bin/env bash
# Print current=true if this pushed commit may still build and move its channel
# tag: it is the branch tip, or everything after it on the branch is
# documentation that builds nothing. Otherwise a newer commit owns the channel
# and this run must not publish over it. A manual run is always current. Fails
# if GitHub cannot be asked, so that an error is never read as an answer.
set -euo pipefail
: "${GITHUB_REPOSITORY:?}" "${GITHUB_SHA:?}" "${GITHUB_REF_NAME:?}" "${GITHUB_EVENT_NAME:?}"
current=true
if [ "$GITHUB_EVENT_NAME" = push ]; then
  tip=$(gh api "repos/$GITHUB_REPOSITORY/git/ref/heads/$GITHUB_REF_NAME" --jq .object.sha)
  [[ $tip =~ ^[0-9a-f]{40}$ ]]
  if [ "$tip" != "$GITHUB_SHA" ]; then
    code=0
    bash "$(dirname "$0")/docs-only.sh" "$GITHUB_SHA" "$tip" || code=$?
    case "$code" in
      0) ;;
      1) current=false
         echo "::notice::$GITHUB_SHA is superseded on $GITHUB_REF_NAME by $tip" >&2 ;;
      *) echo "::error::Could not compare $GITHUB_SHA with $tip" >&2; exit 1 ;;
    esac
  fi
fi
echo "current=$current"
