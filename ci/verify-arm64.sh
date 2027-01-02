#!/usr/bin/env bash
# Verify the published ARM image by digest on the emulated runner.
set -euo pipefail
: "${LUMO_IMAGE:?}" "${GITHUB_SHA:?}"
# The nightly run tests dev from a run that GitHub starts on main.
revision=${LUMO_REVISION:-$GITHUB_SHA}
docker run --rm --platform linux/arm64 --network none --read-only -v /app/data \
  "$LUMO_IMAGE" sh -ec '
    test "$(uname -m)" = aarch64
    test "$REVISION" = "$1"
    test "$(id -u)" = 1000
    /lumo doctor
  ' sh "$revision"
