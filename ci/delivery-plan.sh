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

# The merge commit of a pull request from a branch that was up to date has the
# tree of that branch's head. Reuse the result only of a run in this repository
# that passed the image, unit and check jobs on exactly that head.
tested_tree() {
  local source id passed
  [ "$(api "git/commits/$GITHUB_SHA" --jq '.parents | length')" = 2 ] || return 1
  source=$(api "git/commits/$GITHUB_SHA" --jq '.parents[1].sha')
  [ "$(api "git/commits/$source" --jq .tree.sha)" = "$(api "git/commits/$GITHUB_SHA" --jq .tree.sha)" ] || return 1
  for id in $(api "actions/workflows/delivery.yml/runs?head_sha=$source&event=pull_request&status=success&per_page=20" \
      --jq ".workflow_runs[] | select(.head_repository.full_name == \"$GITHUB_REPOSITORY\") | .id"); do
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
    elif bash "$here/docs-only.sh" "${BEFORE:-}" "$GITHUB_SHA"; then
      mode=none reason='only documentation changed'
    else
      mode=fast arches='["amd64"]' reason='push to dev: unit and API tests, amd64 image'
      cancel_older
    fi ;;
  push:refs/heads/main)
    if bash "$here/docs-only.sh" "${BEFORE:-}" "$GITHUB_SHA"; then
      mode=none reason='only documentation changed'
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
