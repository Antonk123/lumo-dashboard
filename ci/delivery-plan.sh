#!/usr/bin/env bash
# Decide what this Delivery run has to do and print it for $GITHUB_OUTPUT.
#
#   full     every test and both platforms: pull requests and manual runs
#   fast     a push to dev: unit and API tests and an amd64 image
#   promote  a push to main whose exact tree a pull request run already tested
#            in full: build both platforms from this commit and publish
#   none     nothing to build: only documentation changed, or dev was moved to
#            the commit that main already published
set -euo pipefail
: "${GITHUB_REPOSITORY:?}" "${GITHUB_SHA:?}" "${GITHUB_EVENT_NAME:?}" "${GITHUB_REF:?}" "${GITHUB_RUN_NUMBER:?}"
here=$(dirname "$0")
api() { gh api "repos/$GITHUB_REPOSITORY/$1" "${@:2}"; }
image="ghcr.io/$(echo "$GITHUB_REPOSITORY" | tr "[:upper:]" "[:lower:]")"
digest() { docker buildx imagetools inspect "$image:$1" --format '{{.Manifest.Digest}}' 2>/dev/null || true; }
# The commit that a channel tag's image was built from, or nothing.
revision() {
  docker buildx imagetools inspect "$image:$1" --format '{{json .Image}}' 2>/dev/null |
    jq -r '[.. | objects | .Labels? | objects | ."org.opencontainers.image.revision" // empty] | unique | if length == 1 then .[0] else empty end' || true
}
# Documentation only since the image that the channel holds. Comparing with the
# channel and not with the previous commit means that a commit whose own run
# never published is still built by the next push.
docs_since() { local from; from=$(revision "$1"); [ -n "$from" ] && bash "$here/docs-only.sh" "$from" "$GITHUB_SHA"; }

# A pull request run tests the merge of the pull request into its base, and its
# check job then uploads an artifact named for the tree it tested. Reuse a
# result only if that tree is exactly the tree of this commit, and the run was
# a pull request run of this repository's own branch that passed the image,
# unit and check jobs.
tested_tree() {
  local tree id passed
  tree=$(api "git/commits/$GITHUB_SHA" --jq .tree.sha)
  [[ $tree =~ ^[0-9a-f]{40}$ ]] || return 1
  for id in $(api "actions/artifacts?name=tested-$tree&per_page=20" \
      --jq '.artifacts[] | select(.expired == false) | .workflow_run.id'); do
    [ "$(api "actions/runs/$id" --jq "select(.event == \"pull_request\" and .conclusion == \"success\" and .path == \".github/workflows/delivery.yml\" and .head_repository.full_name == \"$GITHUB_REPOSITORY\" and .repository.full_name == \"$GITHUB_REPOSITORY\") | .id")" = "$id" ] || continue
    passed=$(api "actions/runs/$id/jobs?per_page=100" \
      --jq '[.jobs[] | select((.name == "image" or .name == "unit" or .name == "check") and .conclusion == "success")] | length')
    if [ "$passed" = 3 ]; then echo "$id"; return 0; fi
  done
  return 1
}

# A newer dev commit that will publish makes older unfinished runs pointless.
# A run whose publish job has started is left alone: it checks the tip itself.
cancel_older() {
  local id
  for id in $(api "actions/workflows/delivery.yml/runs?branch=dev&event=push&per_page=20" \
      --jq ".workflow_runs[] | select(.run_number < $GITHUB_RUN_NUMBER and (.status == \"queued\" or .status == \"in_progress\")) | .id"); do
    if [ "$(api "actions/runs/$id/jobs?per_page=100" --jq '[.jobs[] | select(.name == "publish")] | length')" = 0 ]; then
      echo "::notice::Cancelling older dev run $id" >&2
      api "actions/runs/$id/cancel" -X POST >/dev/null || true
    fi
  done
}

mode=full arches='["amd64","arm64"]' reason='pull request or manual run: every test, both platforms'
case "$GITHUB_EVENT_NAME:$GITHUB_REF" in
  push:refs/heads/dev)
    published=$(digest "sha-$GITHUB_SHA")
    if [ -n "$published" ] && [ "$published" = "$(digest latest)" ]; then
      mode=none reason='main already published this commit'
    elif docs_since edge; then
      mode=none reason='only documentation changed since the image that edge holds'
    else
      mode=fast arches='["amd64"]' reason='push to dev: unit and API tests, amd64 image'
      cancel_older
    fi ;;
  push:refs/heads/main)
    if docs_since latest; then
      mode=none reason='only documentation changed since the image that latest holds'
    elif run=$(tested_tree); then
      mode=promote reason="this tree passed every test in pull request run $run"
    else
      reason='push to main without a tested tree: every test, both platforms'
    fi ;;
esac
# The build matrix must not be empty even when no build job runs.
[ "$mode" = none ] && arches='["amd64"]'
echo "mode=$mode"
echo "arches=$arches"
echo "reason=$reason"
