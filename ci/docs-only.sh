#!/usr/bin/env bash
# Exit 0 if every file changed between two commits is documentation that no
# build and no test reads, 1 if anything else changed, 2 if that could not be
# found out. The list is explicit on purpose: a path that is not named here
# always gets a build. `ci/readme-commands.mjs` still runs in the plan job of
# every run, so the README cannot lose its install commands. CHANGELOG.md is
# not listed, because the release workflow needs an image of the commit that
# dates a release.
set -uo pipefail
: "${GITHUB_REPOSITORY:?}"
base=${1:-} head=${2:-}
[[ $base =~ ^[0-9a-f]{40}$ && $head =~ ^[0-9a-f]{40}$ ]] || exit 2
files=$(gh api "repos/$GITHUB_REPOSITORY/compare/$base...$head" --jq '
  if (.status == "ahead" or .status == "identical") and (.files | length) < 300
  then (.files[] | .filename, (.previous_filename // empty)), "."
  else "not a plain forward change" end') || exit 2
[ -n "$files" ] || exit 2
while IFS= read -r file; do
  case "$file" in
    .) ;;
    README.md|CONTRIBUTING.md|SECURITY.md|CLAUDE.md|AGENTS.md|native/README.md) ;;
    docs/*|.github/ISSUE_TEMPLATE/*|.github/pull_request_template.md) ;;
    *) exit 1 ;;
  esac
done <<< "$files"
