#!/usr/bin/env bash
# Exit 0 only if every file changed between two commits is documentation that
# no build and no test reads. The list is explicit on purpose: a path that is
# not named here always gets a build. `ci/readme-commands.mjs` still runs in
# the plan job of every run, so the README cannot lose its install commands.
set -euo pipefail
: "${GITHUB_REPOSITORY:?}"
base=${1:?} head=${2:?}
[[ $base =~ ^[0-9a-f]{40}$ && $head =~ ^[0-9a-f]{40}$ ]] || exit 1
[ "$base" != 0000000000000000000000000000000000000000 ] || exit 1
files=$(gh api "repos/$GITHUB_REPOSITORY/compare/$base...$head" --jq '
  if .status == "diverged" or .status == "behind" or (.files | length) >= 300
  then error("not a plain forward change")
  else .files[] | .filename, (.previous_filename // empty) end') || exit 1
# Nothing changed at all, as when a branch is moved to a commit with the same tree.
[ -n "$files" ] || exit 0
while IFS= read -r file; do
  case "$file" in
    README.md|CHANGELOG.md|CONTRIBUTING.md|SECURITY.md|CLAUDE.md|AGENTS.md|native/README.md) ;;
    docs/*|.github/ISSUE_TEMPLATE/*|.github/pull_request_template.md) ;;
    *) exit 1 ;;
  esac
done <<< "$files"
